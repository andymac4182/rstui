//! Route parsing, guard decisions and history restoration.
use rstui_data::{
    Guard, LinkError, Location, Navigation, RouteAction, RouteLink, RouteStack, RouteTicket, Router,
};

#[test]
fn link_roundtrip_and_typed_filters() {
    let mut link: RouteLink = "/rooms/A%20B/%E2%98%83?zone=today&tag=C++&x=32&flag="
        .parse()
        .unwrap();
    assert_eq!(link.path(), Some(["rooms", "A B", "☃"]));
    assert_eq!(link.path::<2>(), None);
    assert_eq!(link.get("tag"), Some("C++"));
    assert_eq!(link.parameter::<u8>("x"), Ok(Some(32)));
    assert!(link.parameter::<u8>("flag").is_err());
    assert_eq!(link.parameter::<u8>("absent"), Ok(None));
    assert_eq!(
        link.to_string(),
        "/rooms/A%20B/%E2%98%83?flag=&tag=C%2B%2B&x=32&zone=today"
    );
    link.set(["☀#//"], []).unwrap_err();
    assert_eq!(link.path(), Some([]));
    let fields = ["A", "🧶 9?", "100%", "ΩΩΩ", "#&=", "e\u{301}", "%2f"];
    for name in fields {
        for value in fields {
            link.set([name, "a space"], [("x", value), (name, "# /")])
                .unwrap();
            let text = link.to_string();
            link.parse_into(&text).unwrap();
            assert_eq!(link.path(), Some([name, "a space"]));
            assert_eq!(link.get("x"), Some(value));
            assert_eq!(link.get(name), Some("# /"));
            assert_eq!(link.to_string(), text);
        }
    }
    link.parse_into("/?q=abc").unwrap();
    assert_eq!(link.path(), Some([]));
    assert_eq!(link.to_string(), "/?q=abc");
}

#[test]
fn invalid_links_never_expose_partial_segments() {
    use LinkError::*;
    let mut link = RouteLink::default();
    for (input, error) in [
        ("", Syntax),
        ("room", Syntax),
        ("https://example.com", Syntax),
        ("//host", Segment),
        ("/a//b", Segment),
        ("/a/", Segment),
        ("/.", Segment),
        ("/a/%2e.", Segment),
        ("/%2F", Segment),
        ("/b%5Cc", Segment),
        ("/a b", Syntax),
        ("/%00", Control),
        ("/?q=%1B", Control),
        ("/a%", Encoding),
        ("/a%C0%81", Encoding),
        ("/a%zz", Encoding),
        ("/a#b", Syntax),
        ("/x?", Parameter),
        ("/a?=b", Parameter),
        ("/a?x", Parameter),
        ("/x?q=one&%71=two", Duplicate),
        ("/a?x=1&", Parameter),
    ] {
        link.parse_into("/before?test=ok").unwrap();
        assert_eq!(link.parse_into(input), Err(error), "{input}");
        assert_eq!(link.to_string(), "/");
    }
}

type Screen = Location<u32, (usize, u16)>;
type App = Router<u32, (usize, u16)>;
fn screen(id: u32) -> Screen {
    Location::new(id, (0, 1))
}
fn router() -> App {
    Router::new(RouteStack::new(screen(0), 3.try_into().unwrap()))
}
fn allow(_: &Screen, _: &Screen) -> Guard<u32, (usize, u16)> {
    Guard::Allow
}
fn load(step: Navigation) -> RouteTicket {
    let Navigation::Loading(t) = step else {
        panic!("expected a load, got {step:?}")
    };
    t
}

#[test]
fn guard_redirect_preload_and_restore_both_directions() {
    let mut r = router();
    *r.state_mut() = (70_001, 5);
    let start = r.history().clone();
    let action = RouteAction::Push(screen(1));
    let Navigation::Confirm(prompt) = r.navigate(action, |_, _| Guard::Confirm) else {
        panic!()
    };
    assert!(!r.commit(prompt));
    assert_eq!(r.history(), &start);
    let mut checked = 0;
    let ticket = load(
        r.resume(prompt, |old, new| {
            assert_eq!(old.route, 0);
            checked += 1;
            if new.route == 1 {
                Guard::Redirect(screen(2))
            } else {
                Guard::Allow
            }
        })
        .unwrap(),
    );
    assert_eq!(checked, 2);
    assert_eq!(r.target().unwrap().route, 2);
    assert_eq!(r.history(), &start);
    assert!(r.resume(prompt, allow).is_none());
    assert!(!r.cancel(prompt));
    assert!(r.commit(ticket));
    assert!(!r.commit(ticket));
    *r.state_mut() = (17, 2);
    assert_eq!(
        r.navigate(RouteAction::Back, |_, _| Guard::Deny),
        Navigation::Denied
    );
    assert_eq!(r.current().route, 2);
    let b = load(r.navigate(RouteAction::Back, allow));
    assert_eq!(r.target().unwrap().state, (70_001, 5));
    assert!(r.commit(b));
    assert_eq!(r.history().next().unwrap().state, (17, 2));
    let f = load(r.navigate(RouteAction::Forward, allow));
    assert!(r.commit(f));
    assert_eq!(r.current().state, (17, 2));
    let b = load(r.navigate(RouteAction::Back, |_, to| {
        if to.route == 0 {
            Guard::Redirect(screen(3))
        } else {
            Guard::Allow
        }
    }));
    assert!(r.commit(b));
    assert_eq!(r.current().route, 3);
    assert_eq!(r.history().next().unwrap().state, (17, 2));
    assert_eq!(r.history().previous(), None);
    let f = load(r.navigate(RouteAction::Forward, allow));
    assert!(r.commit(f));
    assert_eq!(r.history().previous().unwrap().route, 3);
}

#[test]
fn failed_stale_or_foreign_preloads_and_redirect_loops_cannot_change_history() {
    let mut r = router();
    let mut other = router();
    let start = r.history().clone();
    let stale = load(r.navigate(RouteAction::Push(screen(1)), allow));
    let foreign = load(other.navigate(RouteAction::Push(screen(2)), allow));
    let latest = load(r.navigate(RouteAction::Replace(screen(3)), allow));
    assert!(!r.commit(stale));
    assert!(!r.commit(foreign));
    assert!(r.cancel(latest));
    assert!(!r.commit(latest));
    assert_eq!(
        r.navigate(RouteAction::Back, allow),
        Navigation::Unavailable
    );
    assert_eq!(
        r.navigate(RouteAction::Push(screen(9)), |_, _| Guard::Redirect(
            screen(9)
        )),
        Navigation::RedirectLoop
    );
    assert_eq!(r.history(), &start);
    assert_eq!(r.phase(), Navigation::Idle);
    assert!(r.target().is_none());
}

#[test]
fn staged_history_matches_immediate_history_after_generated_actions() {
    let mut r = router();
    let mut reference = r.history().clone();
    let mut seed = 43_u32;
    for _ in 0..50_000 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let action = match seed >> 30 {
            0 => RouteAction::Push(screen(seed)),
            1 => RouteAction::Back,
            2 => RouteAction::Forward,
            _ => RouteAction::Replace(screen(seed)),
        };
        let result = r.navigate(action.clone(), allow);
        assert_eq!(r.history(), &reference);
        let moved = match result {
            Navigation::Loading(t) if seed % 5 == 0 => {
                assert!(r.cancel(t));
                continue;
            }
            Navigation::Loading(t) => r.commit(t),
            Navigation::Unavailable => false,
            _ => panic!(),
        };
        let expected = match action {
            RouteAction::Push(dest) => {
                reference.push(dest);
                true
            }
            RouteAction::Replace(dest) => {
                reference.replace(dest);
                true
            }
            RouteAction::Back => reference.back(),
            RouteAction::Forward => reference.forward(),
        };
        assert_eq!(moved, expected);
        assert_eq!(r.history(), &reference);
    }
}
