//! The mouse regression guard.
//!
//! Every test drives the real [`KitchenSink`] App through [`Harness`] and
//! synthesises actual [`Event::Mouse`] clicks/scrolls at precise cells. To
//! stay honest about "clicking what you see does the thing", targets are
//! located by **scanning the rendered snapshot** for their label and clicking
//! that cell — so if a screen's `view` layout and its `on_click` hit-test
//! ever drift apart (the whole class of bug this fixes, including clicks
//! after a resize), these fail `cargo test`, which is a CI gate.

use rstui_core::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind, Position, Size,
};
use rstui_kitchen_sink::KitchenSink;
use rstui_runtime::Harness;

fn harness() -> Harness<KitchenSink> {
    Harness::new(KitchenSink::new(Size::new(120, 40)), 120, 40)
}
fn ch(c: char) -> Event {
    Event::from(KeyEvent::char(c))
}
fn key(code: KeyCode) -> Event {
    Event::from(KeyEvent::from_code(code))
}
fn mouse(h: &mut Harness<KitchenSink>, kind: MouseEventKind, x: u16, y: u16) {
    h.handle(Event::Mouse(MouseEvent::new(
        kind,
        Position::new(x, y),
        KeyModifiers::NONE,
    )));
}
/// A real click is press **and** release at the same cell (no drag).
fn click_at(h: &mut Harness<KitchenSink>, x: u16, y: u16) {
    mouse(h, MouseEventKind::Down(MouseButton::Left), x, y);
    mouse(h, MouseEventKind::Up(MouseButton::Left), x, y);
}
/// A drag-selection: press, move across the row, release.
fn drag(h: &mut Harness<KitchenSink>, x1: u16, y1: u16, x2: u16, y2: u16) {
    mouse(h, MouseEventKind::Down(MouseButton::Left), x1, y1);
    let midx = (x1 + x2) / 2;
    mouse(h, MouseEventKind::Drag(MouseButton::Left), midx, y1);
    mouse(h, MouseEventKind::Drag(MouseButton::Left), x2, y2);
    mouse(h, MouseEventKind::Up(MouseButton::Left), x2, y2);
}
fn scroll(h: &mut Harness<KitchenSink>, up: bool, x: u16, y: u16) {
    let kind = if up {
        MouseEventKind::ScrollUp
    } else {
        MouseEventKind::ScrollDown
    };
    h.handle(Event::Mouse(MouseEvent::new(
        kind,
        Position::new(x, y),
        KeyModifiers::NONE,
    )));
}

/// The first cell (col,row) of `needle` in the current snapshot — the exact
/// terminal coordinate the user would aim at.
fn cell_of(h: &Harness<KitchenSink>, needle: &str) -> (u16, u16) {
    let want: Vec<char> = needle.chars().collect();
    for (y, line) in h.snapshot().lines().enumerate() {
        let chars: Vec<char> = line.chars().collect();
        if chars.len() < want.len() {
            continue;
        }
        for start in 0..=chars.len() - want.len() {
            if chars[start..start + want.len()] == want[..] {
                return (start as u16, y as u16);
            }
        }
    }
    panic!("snapshot does not contain {needle:?}:\n{}", h.snapshot());
}
/// Click the centre of `needle`'s label.
fn click_label(h: &mut Harness<KitchenSink>, needle: &str) {
    let (x, y) = cell_of(h, needle);
    click_at(h, x + (needle.chars().count() as u16) / 2, y);
}

#[test]
fn clicking_a_rail_row_selects_that_screen() {
    let mut h = harness();
    // The rail lists every screen; click the "Kanban Board" row.
    click_label(&mut h, "Kanban Board");
    let s = h.snapshot();
    assert!(s.contains("Backlog"), "rail click opened Kanban:\n{s}");
}

#[test]
fn tab_strip_click_selects_the_clicked_tab_not_an_even_split() {
    let mut h = harness();
    h.handle(ch('3')); // Navigation (default sub-tab: List)
    assert!(h.snapshot().contains("fruit"), "navigation List shows");
    // Variable-width titles: an even-split hit-test would mis-select here.
    click_label(&mut h, "Table");
    assert!(
        h.snapshot().contains("people"),
        "clicking the Table tab shows the table:\n{}",
        h.snapshot()
    );
    click_label(&mut h, "Tree");
    assert!(
        h.snapshot().contains("files"),
        "clicking the Tree tab shows the tree:\n{}",
        h.snapshot()
    );
}

#[test]
fn markdown_link_click_follows_the_href() {
    let mut h = harness();
    h.handle(ch('7')); // Rich Text
    h.handle(key(KeyCode::Right)); // → Markdown sub-tab
    assert!(h.snapshot().contains("Markdown"), "on the Markdown tab");
    click_label(&mut h, "the rstui repo"); // the [text](href) label
    let s = h.snapshot();
    assert!(
        s.contains("Open link") && s.contains("github.com/andymac4182/rstui"),
        "clicking the markdown link toasts its href:\n{s}"
    );
}

#[test]
fn welcome_tour_markdown_link_click_works_too() {
    let mut h = harness();
    h.handle(ch('1')); // Welcome (its Markdown tour has a link)
    click_label(&mut h, "the rstui repo");
    assert!(
        h.snapshot().contains("Open link"),
        "the welcome tour link is clickable:\n{}",
        h.snapshot()
    );
}

#[test]
fn list_row_click_selects_the_row() {
    let mut h = harness();
    h.handle(ch('3')); // Navigation, List tab
    click_label(&mut h, "Cherry"); // a fruit row
    assert!(
        h.snapshot().contains("Picked Cherry"),
        "clicking a list row picks it:\n{}",
        h.snapshot()
    );
}

#[test]
fn dashboard_kpi_card_click_selects_it() {
    let mut h = harness();
    h.handle(ch(':'));
    for c in "dashboard".chars() {
        h.handle(ch(c));
    }
    h.handle(key(KeyCode::Enter));
    click_label(&mut h, "Active users");
    assert!(
        h.snapshot().contains("Selected Active users"),
        "clicking a KPI card selects it:\n{}",
        h.snapshot()
    );
}

#[test]
fn login_button_click_submits() {
    let mut h = harness();
    h.handle(ch(':'));
    for c in "sign in".chars() {
        h.handle(ch(c));
    }
    h.handle(key(KeyCode::Enter));
    // Click the Sign in button with both fields empty → validation error.
    click_label(&mut h, "Sign in");
    assert!(
        h.snapshot().contains("Sign-in failed"),
        "clicking the button submits (and validates):\n{}",
        h.snapshot()
    );
}

#[test]
fn clicks_are_still_correct_after_a_resize() {
    // This is the regression the geometry-capture fix exists for: before it,
    // hit-testing used a guessed size, so a click after a resize landed in
    // the wrong place. The target is found by snapshot scan, so the test
    // asserts the *rendered* geometry and the click math agree post-reflow.
    let mut h = harness();
    h.resize(94, 26);
    h.handle(ch('3')); // Navigation
    click_label(&mut h, "Menu"); // a tab, at the reflowed coordinates
    assert!(
        h.snapshot().contains("actions"),
        "tab click correct after resize:\n{}",
        h.snapshot()
    );
    h.resize(140, 44);
    click_label(&mut h, "Sign In"); // a rail row, at the new geometry
    assert!(
        h.snapshot().contains("Password"),
        "rail click correct after a second resize:\n{}",
        h.snapshot()
    );
}

#[test]
fn scroll_wheel_routes_to_the_content_under_the_pointer() {
    let mut h = harness();
    h.handle(ch('7')); // Rich Text, Paragraph tab (scrollable)
    let before = h.snapshot();
    // Scroll inside the content area.
    for _ in 0..6 {
        scroll(&mut h, false, 60, 20);
    }
    let after = h.snapshot();
    assert!(h.is_running());
    assert_ne!(before, after, "wheel scrolled the paragraph");
    for _ in 0..10 {
        scroll(&mut h, true, 60, 20); // back up; must not panic/underflow
    }
    assert!(h.is_running());
}

#[test]
fn clicking_every_screen_never_panics() {
    // Visit every screen via the palette and click around the content +
    // rail + chrome. on_click must be total everywhere (no panic, no hang).
    let screens = [
        "Welcome",
        "Forms",
        "Navigation",
        "Data Display",
        "Feedback",
        "Containers",
        "Rich Text",
        "Colour Lab",
        "Chat",
        "Mail",
        "Files",
        "Dashboard",
        "Music Player",
        "Code Editor",
        "Settings",
        "Sign In",
        "Kanban",
        "Live Logs",
    ];
    for name in screens {
        let mut h = harness();
        h.handle(ch(':'));
        for c in name.chars() {
            h.handle(ch(c));
        }
        h.handle(key(KeyCode::Enter));
        // A spray of clicks across the whole surface.
        for &(x, y) in &[
            (5u16, 4u16), // rail
            (60, 2),      // header
            (60, 20),     // content middle
            (118, 38),    // content bottom-right
            (23, 2),      // content top-left
            (60, 39),     // footer
        ] {
            click_at(&mut h, x, y);
        }
        scroll(&mut h, false, 60, 20);
        scroll(&mut h, true, 60, 20);
        assert!(h.is_running(), "{name}: clicks kept it running");
        assert!(!h.snapshot().is_empty(), "{name}: still renders");
    }
}

/// Drag across exactly the cells of `needle` on its row.
fn select_word(h: &mut Harness<KitchenSink>, needle: &str) {
    let (x, y) = cell_of(h, needle);
    drag(h, x, y, x + needle.chars().count() as u16 - 1, y);
}

/// A unique, letters-only sentinel the clipboard tests *type in themselves*
/// so the assertions own their exact content and can never be broken by a
/// demo screen reseed. Chosen to never collide with chrome or any seed.
const CLIP: &str = "ZQWFCLIPMARK";

/// Type a literal string into the focused editable, one key event per char
/// (exactly what a user pressing keys produces).
fn type_text(h: &mut Harness<KitchenSink>, s: &str) {
    for c in s.chars() {
        h.handle(ch(c));
    }
}

/// The first run of ≥4 ASCII letters rendered **strictly inside the content
/// panel** (never the header/sidebar/border/footer), with its cell.
///
/// This is the reliability fix: the clipboard tests used to drag a
/// *hard-coded demo word* (`"KitchenSink"`, `"Morning"`, `"tiny"`,
/// `"blockers"`, `"CommonMark"`, …), so every reseed of a demo screen
/// silently broke them (4ccc7c7 → ee0a0cc, repeatedly red on `main`).
/// Reading the target *out of the actual render* makes them invariant to
/// what any screen happens to seed: the test still proves "drag what you
/// see → that exact text is on the clipboard", but cannot rot.
///
/// The window is a safe interior, derived from the snapshot's own size
/// (so it adapts to a resized harness): the rail is a fixed 20 columns
/// then a bordered content panel, so starting at column 26 clears the
/// rail and the panel border, and staying four rows off every edge clears
/// the header, footer, title and borders for every content screen.
fn content_word(h: &Harness<KitchenSink>) -> (u16, u16, String) {
    let snap = h.snapshot();
    let nlines = snap.lines().count();
    for (y, line) in snap.lines().enumerate() {
        if y < 4 || y + 4 >= nlines {
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let hi = chars.len().saturating_sub(3);
        let mut x = 26usize;
        while x < hi {
            if chars[x].is_ascii_alphabetic() {
                let start = x;
                while x < hi && chars[x].is_ascii_alphabetic() {
                    x += 1;
                }
                if x - start >= 4 {
                    return (start as u16, y as u16, chars[start..x].iter().collect());
                }
            } else {
                x += 1;
            }
        }
    }
    panic!("no content word inside the content panel:\n{snap}");
}

/// Drag-select `word` at `(x, y)` (it must be a single rendered run on one
/// row) and assert the clipboard/selection holds **exactly** it — the
/// round-trip the "clipboard is reliable" guarantee rests on.
fn drag_word(h: &mut Harness<KitchenSink>, x: u16, y: u16, word: &str) {
    drag(h, x, y, x + word.chars().count() as u16 - 1, y);
}

#[test]
fn dragging_selects_and_copies_markdown_text() {
    let mut h = harness();
    h.handle(ch('7')); // Rich Text
    h.handle(key(KeyCode::Right)); // → Markdown sub-tab
    // Drag whatever word the Markdown body actually renders (not a
    // hard-coded seed token) and prove the clipboard holds *exactly* it.
    let (x, y, word) = content_word(&h);
    drag_word(&mut h, x, y, &word);
    assert!(
        h.snapshot().contains("Copied"),
        "the auto-copy is confirmed:\n{}",
        h.snapshot()
    );
    assert_eq!(
        h.app().clipboard().trim(),
        word,
        "a read-only render auto-copies exactly the covered text"
    );
}

#[test]
fn dragging_selects_paragraph_prose() {
    let mut h = harness();
    h.handle(ch('7')); // Rich Text, Paragraph tab (default)
    let (x, y, word) = content_word(&h); // whatever prose actually renders
    drag_word(&mut h, x, y, &word);
    assert!(
        h.snapshot().contains("Copied"),
        "drag-select over a Paragraph confirms the copy:\n{}",
        h.snapshot()
    );
    assert_eq!(
        h.app().clipboard().trim(),
        word,
        "drag-select over a Paragraph copies exactly the prose dragged"
    );
}

#[test]
fn a_plain_click_does_not_copy_anything() {
    let mut h = harness();
    h.handle(ch('7'));
    // Press + release on the same cell is a click, not a selection.
    click_at(&mut h, 60, 20);
    assert!(
        !h.snapshot().contains("Copied"),
        "a click must not leave/copy a selection:\n{}",
        h.snapshot()
    );
    assert!(h.is_running());
}

#[test]
fn selection_is_correct_after_a_resize() {
    // Same regression family as clicks: the highlight + extracted text must
    // follow the *rendered* geometry, not a guessed size.
    let mut h = harness();
    h.resize(96, 28);
    h.handle(ch('7'));
    h.handle(key(KeyCode::Right)); // Markdown tab
    let (x, y, word) = content_word(&h);
    drag_word(&mut h, x, y, &word);
    assert!(
        h.snapshot().contains("Copied"),
        "drag-select still copies after a resize:\n{}",
        h.snapshot()
    );
    assert_eq!(
        h.app().clipboard().trim(),
        word,
        "after a resize the copy still tracks the rendered geometry exactly"
    );
}

#[test]
fn navigating_after_a_selection_clears_it_without_panicking() {
    let mut h = harness();
    h.handle(ch('7'));
    h.handle(key(KeyCode::Right));
    let (x, y, word) = content_word(&h);
    drag_word(&mut h, x, y, &word);
    assert!(h.snapshot().contains("Copied"));
    assert_eq!(h.app().clipboard().trim(), word);
    // A navigation key drops the stale selection; the app stays healthy.
    h.handle(ch('1')); // jump to Welcome
    assert!(h.is_running());
    assert!(h.snapshot().contains("Welcome"));
}

/// Open a screen by fuzzy command-palette query.
fn goto(h: &mut Harness<KitchenSink>, query: &str) {
    h.handle(ch(':'));
    for c in query.chars() {
        h.handle(ch(c));
    }
    h.handle(key(KeyCode::Enter));
}

#[test]
fn data_diff_selection_stays_inside_the_diff_panel() {
    // The Data screen puts the Diff panel directly left of the Accordion on
    // the same rows. A drag that runs far right + down would, unclamped,
    // copy the Accordion too. It must not.
    let mut h = harness();
    goto(&mut h, "Data Display");
    let (x, y) = cell_of(&h, "render(area");
    drag(&mut h, x, y, x + 90, y + 8); // way past the diff, into the accordion
    let sel = h.app().clipboard();
    assert!(!sel.is_empty(), "something was selected");
    assert!(
        sel.contains("render(area") || sel.contains("pad"),
        "selection holds the diff text: {sel:?}"
    );
    for bad in ["Rendering", "Layout", "Events", "Concepts"] {
        assert!(
            !sel.contains(bad),
            "selection must NOT cross into the Accordion ({bad:?}): {sel:?}"
        );
    }
    assert!(h.snapshot().contains("Copied"));
}

#[test]
fn welcome_tour_selection_excludes_the_quickstart_card() {
    let mut h = harness();
    h.handle(ch('1')); // Welcome: Markdown tour (left) | Card (right)
    let (x, y) = cell_of(&h, "interactive"); // a tour-only word
    drag(&mut h, x, y, x + 80, y + 4); // would cross into the Card
    let sel = h.app().clipboard();
    assert!(
        sel.to_lowercase().contains("interactive"),
        "tour text selected: {sel:?}"
    );
    for bad in ["Quickstart", "Forms & Input", "Welcome (here)"] {
        assert!(
            !sel.contains(bad),
            "selection must NOT cross into the Card ({bad:?}): {sel:?}"
        );
    }
}

#[test]
fn markdown_code_block_is_selectable() {
    let mut h = harness();
    h.handle(ch('7'));
    h.handle(key(KeyCode::Right)); // Markdown sub-tab
    // The handbook is a long scrollable document now, so the first fenced
    // code block is below the fold — page down to it like a real reader
    // would (this also exercises the new PgDn paging on the screen).
    for _ in 0..40 {
        if h.snapshot().contains("fn render") {
            break;
        }
        h.handle(key(KeyCode::PageDown));
    }
    let (x, y) = cell_of(&h, "fn render"); // inside the ``` code block
    drag(&mut h, x, y, x + 40, y);
    assert!(
        h.app().clipboard().contains("fn render"),
        "the code block is selectable: {:?}",
        h.app().clipboard()
    );
}

#[test]
fn dragging_a_markdown_link_selects_its_label_and_does_not_follow_it() {
    let mut h = harness();
    h.handle(ch('7'));
    h.handle(key(KeyCode::Right));
    select_word(&mut h, "the rstui repo"); // a [label](href)
    let sel = h.app().clipboard();
    assert!(
        sel.contains("the rstui repo"),
        "the link label is selected by a drag: {sel:?}"
    );
    assert!(
        !h.snapshot().contains("Open link"),
        "a drag selects the link; it must not follow it"
    );
}

#[test]
fn clicking_a_markdown_link_still_follows_it() {
    // The click path (press + release, no drag) must still open the link.
    let mut h = harness();
    h.handle(ch('7'));
    h.handle(key(KeyCode::Right));
    click_label(&mut h, "the rstui repo");
    let s = h.snapshot();
    assert!(
        s.contains("Open link") && s.contains("github.com/andymac4182/rstui"),
        "a plain click on the link follows the href:\n{s}"
    );
}

#[test]
fn a_selection_never_includes_a_panel_border() {
    let mut h = harness();
    h.handle(ch('7')); // Rich Text, framed Paragraph body
    let (x, y) = cell_of(&h, "three-level"); // in the prose's first line
    drag(&mut h, x, y, x + 200, y + 60); // far past the panel on both axes
    let sel = h.app().clipboard();
    assert!(!sel.is_empty());
    for g in ['│', '─', '╭', '╮', '╰', '╯', '┌', '┐', '└', '┘'] {
        assert!(
            !sel.contains(g),
            "a selection must never include a border glyph {g:?}: {sel:?}"
        );
    }
}

/// A Ctrl-modified key (clipboard chords).
fn ctrl(c: char) -> Event {
    Event::from(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
}

#[test]
fn ctrl_c_quits_only_when_nothing_is_selected() {
    let mut h = harness();
    h.handle(ctrl('c'));
    assert!(!h.is_running(), "Ctrl+C with no selection still quits");
}

#[test]
fn editable_container_keeps_the_selection_until_ctrl_c_copies_it() {
    // Chat is editable → its drag-selection is NOT auto-copied; it stays
    // live with a hint, and Ctrl+C performs the copy.
    // An editable container's drag-selection is NOT auto-copied: it stays
    // live with a hint and Ctrl+C performs the copy. The code editor is
    // such a container; the test types its own sentinel so a screen reseed
    // can never break it (the failure mode this whole change removes).
    let mut h = harness();
    goto(&mut h, "Code Editor");
    type_text(&mut h, CLIP);
    let (x, y) = cell_of(&h, CLIP);
    drag_word(&mut h, x, y, CLIP);
    assert!(
        h.snapshot().contains("Selected") && !h.snapshot().contains("Copied"),
        "an editable container leaves it selected, not auto-copied:\n{}",
        h.snapshot()
    );
    assert!(h.app().clipboard().is_empty(), "nothing copied yet");
    h.handle(ctrl('c'));
    assert_eq!(
        h.app().clipboard().trim(),
        CLIP,
        "Ctrl+C copies exactly the still-live selection"
    );
    assert!(h.snapshot().contains("Copied"));
    assert!(
        h.is_running(),
        "Ctrl+C with a selection copies, does not quit"
    );
}

#[test]
fn ctrl_x_cuts_selected_text_out_of_the_code_editor() {
    let mut h = harness();
    goto(&mut h, "Code Editor");
    // Type a unique sentinel into the editor so the test owns the exact
    // text it cuts, independent of whatever the screen seeds (that seed
    // changed three times and broke this test each time — 4ccc7c7, then
    // again, then ee0a0cc).
    type_text(&mut h, CLIP);
    let (x, y) = cell_of(&h, CLIP);
    drag_word(&mut h, x, y, CLIP);
    h.handle(ctrl('x')); // cut
    assert_eq!(
        h.app().clipboard().trim(),
        CLIP,
        "cut puts exactly the selected text on the clipboard"
    );
    assert!(
        !h.snapshot().contains(CLIP),
        "cut removed it from the buffer:\n{}",
        h.snapshot()
    );
    assert!(h.snapshot().contains("Cut"), "the cut is confirmed");
}

#[test]
fn ctrl_v_pastes_the_clipboard_into_a_focused_input() {
    let mut h = harness();
    // Load the clipboard with a known sentinel via a real copy (type →
    // select → Ctrl+C in the editable code editor), then paste it into
    // the Logs filter input: an exact copy→paste round-trip the test
    // fully owns end to end.
    goto(&mut h, "Code Editor");
    type_text(&mut h, CLIP);
    let (x, y) = cell_of(&h, CLIP);
    drag_word(&mut h, x, y, CLIP);
    h.handle(ctrl('c'));
    assert_eq!(h.app().clipboard().trim(), CLIP, "clipboard loaded by copy");
    goto(&mut h, "Live Logs");
    h.handle(ctrl('v'));
    assert!(
        h.snapshot().contains(CLIP),
        "Ctrl+V pasted exactly the clipboard into the filter input:\n{}",
        h.snapshot()
    );
    assert!(h.is_running());
}

/// Audit regression: the Data Grid is a text-entry screen (`is_text_entry`,
/// so the shell binds Ctrl+V → Paste there) but its `on_paste` was missing
/// from the screen dispatch, so pasting into a cell being edited silently
/// did nothing. Wire it and prove a paste reaches the in-progress cell
/// editor (the clipboard e2e audit's one real defect).
#[test]
fn paste_lands_in_an_edited_data_grid_cell() {
    let mut h = harness();
    // Load the clipboard with a known sentinel via a real copy.
    goto(&mut h, "Code Editor");
    type_text(&mut h, CLIP);
    let (x, y) = cell_of(&h, CLIP);
    drag_word(&mut h, x, y, CLIP);
    h.handle(ctrl('c'));
    assert_eq!(h.app().clipboard().trim(), CLIP, "clipboard loaded by copy");
    // Open a Data Grid cell for editing, then paste into it.
    goto(&mut h, "Data Grid");
    h.handle(key(KeyCode::Enter)); // begin editing the focused cell
    h.handle(ctrl('v'));
    assert!(
        h.snapshot().contains(CLIP),
        "Ctrl+V must paste into the cell being edited on the Data Grid:\n{}",
        h.snapshot()
    );
    assert!(h.is_running());
}

#[test]
fn kanban_cards_render_their_title_text() {
    // Regression: the card box was 2 rows inside a bordered Block ⇒ zero
    // inner height ⇒ the title never drew. It must be visible on the card.
    let mut h = harness();
    goto(&mut h, "Kanban Board");
    let s = h.snapshot();
    assert!(s.contains("Backlog"), "on the Kanban board:\n{s}");
    assert!(
        s.contains("Audit widget catalog"),
        "the seeded card's title text renders inside the card:\n{s}"
    );
}

#[test]
fn data_grid_header_drag_reorders_the_column_not_a_text_select() {
    // Regression: dragging a column header used to start a text selection
    // (the shell's default) because no screen claimed the press. The Data
    // Grid now claims a header press and reorders on release.
    let mut h = harness();
    goto(&mut h, "Data Grid");
    let s = h.snapshot();
    assert!(
        s.contains("name") && s.contains("team"),
        "headers visible:\n{s}"
    );
    let (nx, ny) = cell_of(&h, "name"); // column 0 header
    let (tx, _) = cell_of(&h, "team"); // column 2 header
    mouse(&mut h, MouseEventKind::Down(MouseButton::Left), nx + 1, ny);
    mouse(
        &mut h,
        MouseEventKind::Drag(MouseButton::Left),
        (nx + tx) / 2,
        ny,
    );
    mouse(&mut h, MouseEventKind::Drag(MouseButton::Left), tx + 1, ny);
    mouse(&mut h, MouseEventKind::Up(MouseButton::Left), tx + 1, ny);
    let s = h.snapshot();
    assert!(
        s.contains("Moved column to position"),
        "the header drag reordered the column (not a text selection):\n{s}"
    );
    // Data-integrity regression: cells are positional, so the seed value
    // "Ada" (the `name` column) must still sit under the *moved* `name`
    // header — not stay behind under another column.
    let (name_x, name_y) = cell_of(&h, "name"); // header at its new position
    let (ada_x, ada_y) = cell_of(&h, "Ada"); // its column's data
    assert!(ada_y > name_y, "Ada is a body row beneath the header");
    assert!(
        (i32::from(ada_x) - i32::from(name_x)).abs() <= 4,
        "the 'name' data ({ada_x}) stays under the 'name' header ({name_x}) \
         after the reorder — columns + row cells moved together:\n{}",
        h.snapshot()
    );
    assert!(h.is_running());
}

#[test]
fn kanban_card_drag_moves_it_to_the_target_column() {
    let mut h = harness();
    goto(&mut h, "Kanban Board");
    assert!(h.snapshot().contains("Backlog"), "Kanban opened");
    // Column headers locate the columns; `by` is the column-0 top row, so a
    // press at `by + 4` lands on its first card (cards start 3 rows down).
    let (bx, by) = cell_of(&h, "Backlog");
    let (dx, _) = cell_of(&h, "Done");
    let card_y = by + 4;
    // Press the first Backlog card, drag it across to the Done column.
    mouse(
        &mut h,
        MouseEventKind::Down(MouseButton::Left),
        bx + 1,
        card_y,
    );
    mouse(
        &mut h,
        MouseEventKind::Drag(MouseButton::Left),
        (bx + dx) / 2,
        card_y,
    );
    mouse(
        &mut h,
        MouseEventKind::Drag(MouseButton::Left),
        dx + 1,
        card_y,
    );
    mouse(
        &mut h,
        MouseEventKind::Up(MouseButton::Left),
        dx + 1,
        card_y,
    );
    assert!(
        h.snapshot().contains("Moved to Done"),
        "dragging a card to the Done column moved it there:\n{}",
        h.snapshot()
    );
    assert!(h.is_running());
}

#[test]
fn kanban_press_drag_release_never_panics() {
    let mut h = harness();
    goto(&mut h, "Kanban Board");
    let (bx, by) = cell_of(&h, "Backlog");
    // Pick a card, then flail the pointer (including off the board) and
    // release in the *same* column — a no-op move that must never panic.
    mouse(
        &mut h,
        MouseEventKind::Down(MouseButton::Left),
        bx + 1,
        by + 4,
    );
    for (x, y) in [(0u16, 0u16), (119, 39), (bx + 1, by + 7), (bx + 2, by + 4)] {
        mouse(&mut h, MouseEventKind::Drag(MouseButton::Left), x, y);
        assert!(h.is_running(), "a card drag must never quit the app");
    }
    mouse(
        &mut h,
        MouseEventKind::Up(MouseButton::Left),
        bx + 2,
        by + 4,
    );
    assert!(h.is_running());
    assert!(
        h.snapshot().contains("Backlog"),
        "the board still renders after a flailing drag"
    );
}

#[test]
fn board_keeps_only_the_current_drop_target_and_restores_covered_content() {
    let mut h = Harness::new(KitchenSink::new(Size::new(400, 120)), 400, 120);
    goto(&mut h, "Kanban Board");
    let (sx, sy) = cell_of(&h, "Audit widget catalog");
    let (dx, _) = cell_of(&h, "Review");
    let (ex, _) = cell_of(&h, "In Progress");
    let before = h.snapshot();
    mouse(&mut h, MouseEventKind::Down(MouseButton::Left), sx, sy);
    for (x, title) in [(dx, "Review"), (ex, "In Progress"), (dx, "Review")] {
        mouse(&mut h, MouseEventKind::Drag(MouseButton::Left), x, sy);
        let now = h.snapshot();
        assert_eq!(now.matches('⤵').count(), 1);
        assert!(now.contains(&format!("{title} ⤵")));
        assert_eq!(now.matches("Audit widget catalog").count(), 2);
    }
    // Dropping outside cancels the drag, including the last marker.
    mouse(&mut h, MouseEventKind::Up(MouseButton::Left), 0, 0);
    // The frame rate in the first row is live.
    assert!(h.snapshot().lines().skip(1).eq(before.lines().skip(1)));
}

#[test]
fn kanban_does_not_pick_up_cards_from_headers_or_borders() {
    let mut h = harness();
    goto(&mut h, "Kanban Board");
    let (bx, by) = cell_of(&h, "Backlog");
    let (dx, _) = cell_of(&h, "Done");
    for (x, y) in [(bx, by), (bx, by + 1), (bx, by + 2), (bx - 2, by + 4)] {
        drag(&mut h, x, y, dx, by + 5);
        assert!(!h.snapshot().contains("Moved to"));
    }
}

#[test]
fn kanban_cancels_interrupted_drags_and_ignores_stray_releases() {
    let mut h = harness();
    goto(&mut h, "Kanban Board");
    let (bx, by) = cell_of(&h, "Backlog");
    let (dx, _) = cell_of(&h, "Done");
    for event in [
        Event::FocusLost,
        key(KeyCode::Esc),
        Event::Resize(Size::new(120, 40)),
    ] {
        mouse(&mut h, MouseEventKind::Down(MouseButton::Left), bx, by + 4);
        mouse(&mut h, MouseEventKind::Drag(MouseButton::Left), dx, by + 9);
        assert!(
            h.snapshot().contains("Done ⤵"),
            "drag before {event:?} from {bx},{by} to {dx} displayed:\n{}",
            h.snapshot()
        );
        h.handle(event);
        assert!(!h.snapshot().contains('⤵'));
        mouse(&mut h, MouseEventKind::Up(MouseButton::Left), dx, by + 9);
        assert!(!h.snapshot().contains("Moved to"));
        assert_eq!(h.app().active_screen(), "Kanban Board");
    }
}

#[test]
fn resize_before_the_input_event_invalidates_the_board_preview_and_release() {
    use rstui_core::{Terminal, TestBackend};
    use rstui_runtime::App;
    let mut h = Harness::new(KitchenSink::new(Size::new(400, 120)), 400, 120);
    goto(&mut h, "Kanban Board");
    let (sx, sy) = cell_of(&h, "Audit widget catalog");
    let (dx, _) = cell_of(&h, "In Progress");
    mouse(&mut h, MouseEventKind::Down(MouseButton::Left), sx, sy);
    mouse(&mut h, MouseEventKind::Drag(MouseButton::Left), dx + 6, 22);
    assert_eq!(h.snapshot().matches("Audit widget catalog").count(), 2);

    // The backend discovers the resize on an unrelated draw. No
    // Event::Resize has reached the model yet.
    let mut terminal = Terminal::new(TestBackend::new(240, 80)).unwrap();
    let rendered = terminal.draw(|frame| h.app().view(frame)).unwrap();
    let text: String = rendered.buffer.cells().iter().map(|c| c.symbol).collect();
    assert_eq!(text.matches("Audit widget catalog").count(), 1);
    assert!(!text.contains('⤵'));
    mouse(&mut h, MouseEventKind::Up(MouseButton::Left), 145, 22);
    assert!(!h.snapshot().contains("Moved to"));
    assert_eq!(cell_of(&h, "Audit widget catalog"), (sx, sy));
}
