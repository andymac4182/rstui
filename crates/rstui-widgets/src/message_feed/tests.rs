use super::*;
use std::cell::Cell;

#[derive(Clone)]
struct Post {
    key: u64,
    text: &'static str,
}
impl FeedEntry for Post {
    fn row(&self) -> MessageRow<'_> {
        MessageRow::Post {
            heading: "Me",
            text: self.text,
        }
    }
}

fn post(key: u64) -> Post {
    Post {
        key,
        text: "one two three four five six seven",
    }
}

fn top(h: &FeedHistory<Post>) -> (u64, usize) {
    let row = h.axis.visible(h.offset(), h.extent()).next().unwrap();
    (h.get(row.index).unwrap().key, row.skipped)
}

#[test]
fn prepend_eviction_edits_and_resize_preserve_the_same_post_and_line() {
    let mut h = FeedHistory::new(100);
    for i in 10..110 {
        h.push(post(i));
    }
    h.prepare(12, 8);
    assert!(h.reveal(60, Reveal::Start));
    h.scroll_by(1);
    let anchor = top(&h);
    assert_eq!(anchor, (70, 1));
    for i in (0..10).rev() {
        assert_eq!(h.prepend(post(i)).unwrap().key, i + 100);
    }
    h.prepare(12, 8);
    assert_eq!(anchor, top(&h));
    h.get_mut(69).unwrap().text = "edited";
    h.prepare(12, 8);
    assert_eq!(anchor, top(&h));
    for i in 0..50 {
        assert_eq!(h.push(post(100 + i)).unwrap().key, i);
    }
    h.prepare(12, 8);
    assert_eq!(anchor, top(&h));
    h.prepare(0, 0);
    h.prepare(23, 12);
    assert_eq!(anchor, top(&h));
    h.latest();
    assert!(h.following());
    h.push(post(200));
    h.prepare(10, 12);
    assert_eq!(h.offset() + 12, h.total());
    assert_eq!(h.len(), 100);
    assert_eq!(h.prepare(10, 12), 0);
    h.clear();
    assert!(h.is_empty() && h.following());
    assert_eq!((h.total(), h.offset()), (0, 0));
}

#[test]
fn a_large_burst_only_measures_the_exposed_tail() {
    let mut h = FeedHistory::new(10_000);
    for i in 0..20_000 {
        h.push(post(i));
    }
    assert!(h.prepare(400, 120) <= 124);
    assert_eq!(h.prepare(400, 120), 0);
    assert_eq!(h.len(), 10_000);
    let mut b = Buffer::empty(Rect::new(0, 0, 400, 120));
    MessageFeed::new(&h).render(b.area(), &mut b);
    assert_eq!(
        MessageFeed::new(&h).hit_test(b.area(), Position::new(44, 119)),
        Some(FeedHit::Entry(9999))
    );
    assert_eq!(b.get(Position::new(0, 119)).unwrap().symbol, 'o');
    for _ in 0..20 {
        h.scroll_by(-1);
    }
    h.push(post(20_000));
    assert!(h.prepare(400, 120) <= 2);
}

#[test]
fn wrapped_unicode_hit_testing_and_clipping_share_one_index() {
    let mut h = FeedHistory::new(6);
    for row in [
        MessageRow::LoadOlder("older"),
        MessageRow::Retry("retry"),
        MessageRow::Day("Sun"),
        MessageRow::Unread("new"),
        MessageRow::Post {
            heading: "Ana",
            text: "一二三四五六七\ncafé",
        },
        MessageRow::Loading("…"),
    ] {
        h.push(row);
    }
    h.prepare(6, 6);
    h.reveal(0, Reveal::Start);
    let area = Rect::new(7, 3, 6, 6);
    let view = MessageFeed::new(&h);
    assert_eq!(
        view.hit_test(area, Position::new(7, 3)),
        Some(FeedHit::Older(0))
    );
    assert_eq!(
        view.hit_test(area, Position::new(8, 4)),
        Some(FeedHit::Retry(1))
    );
    assert_eq!(
        view.hit_test(area, Position::new(8, 8)),
        Some(FeedHit::Latest)
    );
    assert_eq!(view.hit_test(area, Position::new(6, 4)), None);
    let mut b = Buffer::empty(area);
    view.render(area, &mut b);
    h.latest();
    let mut full = Buffer::empty(area);
    MessageFeed::new(&h).render(area, &mut full);
    let mut crop = Buffer::empty(Rect::new(7, 4, 6, 4));
    MessageFeed::new(&h).render(area, &mut crop);
    assert_eq!(crop.cells(), &full.cells()[6..30]);
    let mut expected = Buffer::empty(area);
    Paragraph::plain("一二三四五六七\ncafé")
        .wrap(Wrap { trim: true })
        .render(Rect::new(7, 5, 6, 3), &mut expected);
    assert_eq!(&full.cells()[12..30], &expected.cells()[12..30]);
    for y in 4..8 {
        assert_eq!(
            MessageFeed::new(&h).hit_test(area, Position::new(7, y)),
            Some(FeedHit::Entry(4))
        );
    }
}

#[test]
fn zero_capacity_single_cell_and_long_row_offsets_are_total() {
    let mut h = FeedHistory::new(0);
    assert_eq!(h.push(MessageRow::Retry("R")), Some(MessageRow::Retry("R")));
    assert_eq!(
        h.prepend(MessageRow::Retry("R")),
        Some(MessageRow::Retry("R"))
    );
    h.scroll_by(isize::MAX);
    assert!(!h.reveal(0, Reveal::Start));
    let text = "x\n".repeat(65_539) + "z";
    let mut h = FeedHistory::new(1);
    h.push(MessageRow::Post {
        heading: "",
        text: &text,
    });
    h.prepare(1, 1);
    let mut b = Buffer::empty(Rect::new(0, 0, 1, 1));
    MessageFeed::new(&h).render(b.area(), &mut b);
    assert_eq!(b.cells()[0].symbol, 'z');
    h.scroll_by(-1);
    MessageFeed::new(&h).render(b.area(), &mut b);
    assert_eq!(b.cells()[0].symbol, 'x');
}

#[test]
fn channel_directory_visits_only_the_intersection_and_fits_badges() {
    let visits = Cell::new(0);
    let make = || {
        ChannelList::new(100_000, |i| {
            visits.set(visits.get() + 1);
            Channel {
                name: "開発",
                unread: i,
                mentioned: true,
                muted: false,
            }
        })
        .selected(99_993)
        .offset(usize::MAX)
    };
    let mut buf = Buffer::empty(Rect::new(3, 5, 14, 2));
    let area = Rect::new(3, 2, 14, 10);
    assert_eq!(make().hit_test(area, Position::new(4, 5)), Some(99_993));
    assert_eq!(visits.get(), 0);
    make().render(area, &mut buf);
    assert_eq!(visits.get(), 2);
    let line: String = buf.cells()[8..14].iter().map(|c| c.symbol).collect();
    assert_eq!(line, "@99993");
    assert_ne!(buf.cells()[0].style(), buf.cells()[14].style());
    make().render(Rect::new(4, 5, 1, 1), &mut buf);
    make().render(Rect::new(4, 5, 0, 0), &mut buf);
    assert_eq!(visits.get(), 3);
}
