fn timeline_updates() {
    use rstui_core::Rect;
    // Full update + measure + draw + diff. Only constructing the bounded
    // history and the terminal may allocate. Exercise both eviction ends.
    {
        use rstui_core::{Terminal, TestBackend};
        use rstui_widgets::{Channel, ChannelList, FeedHistory, MessageFeed, MessageRow};
        let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
        let mut history = FeedHistory::new(10_000);
        let post = MessageRow::Post {
            heading: "Mina",
            text: "中 • received\ncontinuation",
        };
        for _ in 0..10_000 {
            history.push(post);
        }
        for frame in 0..24 {
            let start = snapshot();
            if frame % 8 == 3 {
                history.scroll_by(-40);
            }
            if frame % 8 == 6 {
                history.latest();
            }
            if history.following() {
                history.push(post);
            } else {
                history.prepend(post);
            }
            let split = 36 + (frame % 2) as u16;
            history.prepare(400 - split, 120);
            terminal
                .draw(|f| {
                    let list = ChannelList::new(10_000, |i| Channel {
                        name: "# support",
                        unread: i + frame,
                        mentioned: i % 2 == 0,
                        muted: false,
                    })
                    .selected(frame + 9)
                    .offset(frame);
                    f.render_widget(list, Rect::new(0, 0, split, 120));
                    f.render_widget(
                        MessageFeed::new(&history),
                        Rect::new(split, 0, 400 - split, 120),
                    );
                })
                .unwrap();
            if frame > 1 {
                check_allocations(start, "10k rooms + changing message history at 400x120");
            }
        }
    }
}
