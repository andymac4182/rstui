//! The persistent shell around every screen: the header bar, the
//! [`Sidebar`] navigation rail, the framed content panel, the [`StatusBar`]
//! footer, and the global [`HelpOverlay`] / [`CommandPalette`] / [`Drawer`] /
//! [`Modal`] / [`Toast`] layers.
//!
//! Each of those is a real catalog widget doing its real job, not a static
//! sample — driving the app *is* the demo of the chrome.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::fmt::Write;

use rstui_core::{
    Constraint, InlineText, Line, Modifier, Position, Rect, Style, TextEdit, format_inline,
    stylize::Stylize,
};
use rstui_runtime::Frame;
use rstui_widgets::{
    Block, BorderType, CommandPalette, Drawer, DrawerSide, HelpEntry, HelpOverlay, KeymapRow,
    KeymapView, Modal, Paragraph, RowState, Sidebar, SidebarItem, StatusBar, Toast, ToastCorner,
    ToastMessage, WhichKey,
};

use crate::keymap;
use crate::screens::Screen;
use crate::{KitchenSink, Overlay, Pane};

/// Prepare only the currently open overlay. Input, theme changes and
/// keymap edits invalidate these labels. Clock ticks can borrow them.
#[derive(Debug, Default)]
pub(crate) struct OverlayLabels {
    help: OnceCell<Vec<HelpEntry<'static>>>,
    drawer: OnceCell<DrawerLabels>,
    leader: OnceCell<Vec<(Cow<'static, str>, Line<'static>)>>,
}

#[derive(Debug)]
struct DrawerLabels {
    header: InlineText,
    footer: InlineText,
    keys: [InlineText; keymap::Action::shown().len()],
}

/// Raw screen-level keys the keymap deliberately doesn't own (they fall
/// through to the focused screen) — appended to help for completeness.
const RAW_HELP: &[(&str, &str)] = &[
    ("↑ ↓ ← →", "navigate / adjust"),
    ("Enter Space", "activate / toggle"),
    ("PgUp PgDn", "page / scroll"),
    ("Ctrl+T", "theme picker (browse + preview live)"),
];

/// Prefer an exact label over an earlier title containing the same word.
/// Screen labels and the alphabetic part of each title are ASCII. Matching
/// bytes preserves punctuation and icons without allocating lowercase copies.
pub(crate) fn palette_matches(query: &TextEdit) -> impl Iterator<Item = usize> + '_ {
    let q = query.value().as_bytes();
    let exact = Screen::ALL
        .iter()
        .position(|s| s.label().as_bytes().eq_ignore_ascii_case(q));
    let contains = move |s: &str| {
        q.is_empty()
            || s.as_bytes()
                .windows(q.len())
                .any(|part| part.eq_ignore_ascii_case(q))
    };
    exact
        .into_iter()
        .chain(Screen::ALL.iter().enumerate().filter_map(move |(i, s)| {
            (Some(i) != exact && (contains(s.label()) || contains(s.title()))).then_some(i)
        }))
}

/// The title bar: brand on the left, the active screen title centred, the
/// animation clock + palette mode on the right.
pub(crate) fn view_header(ks: &KitchenSink, frame: &mut Frame<'_>, area: Rect) {
    let theme = ks.theme();
    let bar = Style::new().fg(theme.text).bg(theme.raised);
    let buffer = frame.buffer_mut();
    buffer.set_style(area, bar);
    // Reserve enough room for the rate to grow from "---" to a multi-digit
    // number. A changing FPS must never cover the title or shift it around.
    let brand = if area.width >= 72 {
        " rstui ✦ kitchen-sink"
    } else {
        " rstui"
    };
    let end = buffer.set_str(
        area.position(),
        brand,
        bar.fg(theme.accent).add_modifier(Modifier::BOLD),
    );
    let first = end.x.saturating_add(1);
    const METER_SPACE: u16 = 32;
    let meter = area.width >= 48;
    let last = if meter {
        area.right().saturating_sub(METER_SPACE + 1)
    } else {
        area.right()
    };
    let screen = ks.screen();
    for title in [screen.title(), screen.label()] {
        let width = title.chars().count() as u16;
        if width <= last.saturating_sub(first) {
            let centered = area.x + (area.width - width) / 2;
            let x = centered.clamp(first, last - width);
            buffer.set_str(Position::new(x, area.y), title, bar);
            break;
        }
    }
    if !meter {
        return;
    }

    let mut right = ks.header_text.borrow_mut();
    right.clear();
    let _ = write!(
        right,
        "{} · {} · ◴ {:04}",
        ks.fps,
        theme.mode.label(),
        ks.tick() % 10_000
    );
    let rx = area
        .right()
        .saturating_sub(right.chars().count() as u16 + 1);
    buffer.set_str(
        Position::new(rx, area.y),
        &right,
        bar.fg(theme.dim).add_modifier(Modifier::BOLD),
    );
}

/// Screen labels and icons are static across theme and focus changes.
pub(crate) fn sidebar_items() -> Vec<SidebarItem<'static>> {
    Screen::sidebar_rows()
        .map(|row| match row {
            crate::screens::SidebarRow::Group(g) => SidebarItem::group(g),
            crate::screens::SidebarRow::Item(i) => {
                let s = Screen::ALL[i];
                SidebarItem::new(s.label()).icon(s.icon())
            }
        })
        .collect()
}

/// The navigation rail — a live [`Sidebar`] whose selection is the model's
/// `nav` cursor and whose border brightens when the rail has focus.
pub(crate) fn view_sidebar(ks: &KitchenSink, frame: &mut Frame<'_>, area: Rect) {
    let theme = ks.theme();
    let focused = ks.pane() == Pane::Sidebar;
    let inner_rows = area.height.saturating_sub(2);
    let selected = Screen::sidebar_selected_row(ks.nav());
    let offset = Screen::sidebar_offset(ks.nav(), inner_rows);

    let border = if focused {
        theme.border_focused()
    } else {
        theme.border()
    };
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .title_ref(&ks.rail_title)
        .title_style(theme.heading())
        .border_style(border)
        .style(Style::new().fg(theme.text).bg(theme.raised));

    frame.render_widget(
        Sidebar::new(&ks.sidebar_items)
            .selected(Some(selected))
            .offset(offset)
            .block(block)
            .style(Style::new().fg(theme.text).bg(theme.raised))
            .group_style(theme.caption())
            .highlight_style(theme.selection()),
        area,
    );
}

/// The framed content panel; its border brightens when the screen has focus.
pub(crate) fn view_content(ks: &KitchenSink, frame: &mut Frame<'_>, area: Rect) {
    let theme = ks.theme();
    let focused = ks.pane() == Pane::Content;
    let border = if focused {
        theme.border_focused()
    } else {
        theme.border()
    };
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .title_ref(&ks.screen_titles[ks.screen().index()])
        .title_style(theme.heading())
        .border_style(border)
        .style(theme.body());
    let inner = block.inner(area);
    block.render_opaque(area, frame.buffer_mut());
    ks.screen_state()
        .view(ks.screen(), theme, ks.tick(), frame, inner);
}

/// Label data changes on navigation, keymap edits and theme changes.
/// Clip the borrowed segments to the current terminal on every draw.
#[derive(Debug)]
pub(crate) struct Footer {
    key: (Screen, Pane, bool, Style, Style),
    left: rstui_core::InlineText<256>,
    center: rstui_core::InlineText,
    right: rstui_core::InlineText,
}

/// The footer — a real [`StatusBar`]: focus hint left, the screen position
/// centred, the palette mode right.
pub(crate) fn view_footer(ks: &KitchenSink, frame: &mut Frame<'_>, area: Rect) {
    let theme = ks.theme();
    let style = Style::new().fg(theme.dim).bg(theme.raised);
    let highlight = style.fg(theme.accent).add_modifier(Modifier::BOLD);
    let key = (
        ks.screen(),
        ks.pane(),
        ks.keymaps().armed(),
        style,
        highlight,
    );
    let render = |footer: &Footer, frame: &mut Frame<'_>| {
        use rstui_core::Span;
        StatusBar::render_spans(
            area,
            frame.buffer_mut(),
            style,
            [
                &[Span::raw(footer.left.as_str())],
                &[Span::styled(footer.center.as_str(), highlight)],
                &[Span::raw(footer.right.as_str())],
            ],
        );
    };
    let mut cached = ks.footer.borrow_mut();
    if let Some(footer) = cached.as_ref().filter(|footer| footer.key == key) {
        render(footer, frame);
        return;
    }
    let pane = match ks.pane() {
        Pane::Sidebar => "RAIL",
        Pane::Content => "SCREEN",
    };
    // Hints derive from the *live* keymap, so they always show the real
    // keys (per-OS, per-keymap, after any user remap).
    let km = ks.keymaps().effective_ref();
    let (kmname, armed) = ks.keymaps().status();
    let left = rstui_core::InlineText::new(format_args!(
        " {} palette · {} help · {} settings · {} quit",
        km.key_labels(keymap::Action::Palette),
        km.key_labels(keymap::Action::Help),
        km.key_labels(keymap::Action::Drawer),
        km.key_labels(keymap::Action::Quit),
    ));
    let right = if armed {
        rstui_core::format_inline!(" ⟨leader⟩… · {} · {} ", kmname, keymap::Keymaps::os_name())
    } else {
        rstui_core::format_inline!(" {} · {} ", kmname, keymap::Keymaps::os_name())
    };
    let center = rstui_core::format_inline!(
        "[{pane}]  {} / {}",
        ks.screen().index() + 1,
        Screen::ALL.len()
    );
    render(
        cached.insert(Footer {
            key,
            left,
            center,
            right,
        }),
        frame,
    );
}

/// Every floating layer, drawn last so it sits above the screen. Toasts are
/// always drawn (even over an overlay) since they are transient status.
pub(crate) fn view_overlays(ks: &KitchenSink, frame: &mut Frame<'_>, area: Rect, shaded: bool) {
    let theme = ks.theme();
    match ks.overlay() {
        Overlay::None => {}
        Overlay::Help => view_help(ks, frame, area),
        Overlay::Palette => view_palette(ks, frame, area),
        Overlay::Drawer => view_drawer(ks, frame, area, shaded),
        Overlay::ThemePicker => view_theme_picker(ks, frame, area),
        Overlay::QuitConfirm => view_quit_confirm(ks, frame, area),
        Overlay::DevTools => view_devtools(ks, frame, area),
    }

    if !ks.notices().is_empty() {
        let mut newest = ks.notices().iter().rev();
        let msgs: [_; 4] = std::array::from_fn(|_| {
            newest.next().map_or_else(ToastMessage::default, |n| {
                ToastMessage::plain(n.level, &n.body)
            })
        });
        frame.render_widget(
            Toast::new(&msgs[..ks.notices().len()])
                .corner(ToastCorner::TopRight)
                .max_visible(4)
                .gap(1)
                .style(Style::new().fg(theme.text).bg(theme.surface)),
            area,
        );
    }
    let _ = theme;
}

/// The transient **which-key** popup: while a leader/prefix is armed, a
/// small bottom-anchored panel of `key → action` so the sequence is
/// *discoverable*, not memorised (the opencode / Helix idiom). A pure
/// projection of [`Keymaps::continuations`](keymap::Keymaps::continuations)
/// — the reducer owns the armed state; this only draws it. Drawn last so
/// it floats above the screen; `git-review`/`acp-client` ship no leader
/// map so they never need it.
pub(crate) fn view_which_key(ks: &KitchenSink, frame: &mut Frame<'_>, area: Rect) {
    if !ks.keymaps().armed() {
        return;
    }
    let theme = ks.theme();
    let rows = ks.overlay_labels.leader.get_or_init(|| {
        ks.keymaps()
            .continuations()
            .into_iter()
            .map(|(key, _, help)| (Cow::Owned(key), Line::from(help)))
            .collect()
    });
    if rows.is_empty() {
        return;
    }
    frame.render_widget(
        WhichKey::new(rows)
            .block(
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .title_str(" ⟨leader⟩ ")
                    .title_style(theme.heading()),
            )
            .max_height(12)
            .column_gap(2)
            .style(theme.body())
            .key_style(Style::new().fg(theme.accent))
            .label_style(Style::new().fg(theme.text))
            .backdrop_style(Style::new().fg(theme.dim)),
        area,
    );
}

/// The global help overlay — a real [`HelpOverlay`] built from the **live**
/// keymap (reverse lookup), so a keymap switch or a user remap is reflected
/// immediately (the Textual footer-doesn't-follow bug, done right).
fn view_help(ks: &KitchenSink, frame: &mut Frame<'_>, area: Rect) {
    let theme = ks.theme();
    let entries = ks.overlay_labels.help.get_or_init(|| {
        let km = ks.keymaps().effective_ref();
        keymap::Action::shown()
            .into_iter()
            .map(|action| HelpEntry::new([km.keys_for(action)], action.help()))
            .chain(
                RAW_HELP
                    .iter()
                    .map(|&(keys, desc)| HelpEntry::new([keys], desc)),
            )
            .chain([HelpEntry::new(["k"], "Customise these keybindings ↵")])
            .collect()
    });
    let title = rstui_core::format_inline!(
        " Keyboard · {} · {} ",
        ks.keymaps().active_name(),
        keymap::Keymaps::os_name()
    );
    frame.render_widget(
        HelpOverlay::new(entries)
            .block(
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .title_str(&title)
                    .title_style(theme.heading()),
            )
            .style(theme.body())
            .key_style(theme.accent_text())
            .description_style(theme.body())
            .backdrop_style(Style::new().fg(theme.dim)),
        area,
    );
}

/// The command palette — a real [`CommandPalette`] over an editable query
/// and the live screen matches.
fn view_palette(ks: &KitchenSink, frame: &mut Frame<'_>, area: Rect) {
    let theme = ks.theme();
    let labels = ks.palette_labels.get_or_init(|| {
        Screen::ALL
            .iter()
            .map(|s| Line::from(format!("{}  {}", s.icon(), s.label())))
            .collect()
    });
    let mut palette = CommandPalette::new(ks.palette_query(), &[])
        .highlight(ks.palette_row())
        .focused(true)
        .prompt("› ")
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title_str(" Go to screen ")
                .title_style(theme.heading()),
        )
        .style(theme.body())
        .highlight_style(theme.selection())
        .backdrop_style(Style::new().fg(theme.dim));
    let rows = palette.inner(area).height.saturating_sub(1) as usize;
    palette = palette.offset(ks.palette_row().saturating_sub(rows.saturating_sub(1)));
    let matches = palette_matches(ks.palette_query()).map(|i| &labels[i]);
    palette.render_lines(area, frame.buffer_mut(), matches);
}

pub(crate) fn drawer(ks: &KitchenSink) -> Drawer<'static> {
    let theme = ks.theme();
    Drawer::new()
        .open(true)
        .side(DrawerSide::Right)
        .size(Constraint::Length(match ks.drawer_drag {
            Some((_, previous)) if ks.press != Some(ks.geom.get().area) => previous,
            _ => ks.drawer_width,
        }))
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title_str(" Settings ")
                .border_style(if ks.drawer_drag.is_some() {
                    theme.border_focused()
                } else {
                    Style::new()
                })
                .title_style(theme.heading()),
        )
        .style(theme.body())
        .backdrop_style(Style::new().fg(theme.dim))
}

/// The settings drawer — a real right-side [`Drawer`]; `t` toggles the
/// palette live so the whole colour path is seen to reflow.
fn view_drawer(ks: &KitchenSink, frame: &mut Frame<'_>, area: Rect, shaded: bool) {
    let theme = ks.theme();
    let mut drawer = drawer(ks);
    if shaded {
        drawer = drawer.backdrop_style(Style::new());
    }
    let inner = drawer.inner(area);
    frame.render_widget(drawer, area);

    // The keymap manager is now the shared `KeymapView` widget (the same
    // one git-review and acp-client use) — a pure projection of the *live*
    // keymap, so a switch or a user remap is reflected immediately. The
    // reducer still owns `drawer_sel` and the capture FSM (`rebind`); the
    // widget only draws state and (when wired) reports the clicked row.
    let labels = ks.overlay_labels.drawer.get_or_init(|| {
        let km = ks.keymaps().effective_ref();
        let mut leader = InlineText::<32>::default();
        if let Some(chord) = km.leader {
            chord
                .write_display(&mut leader)
                .expect("writing to InlineText");
        } else {
            leader = "—".into();
        }
        let header = format_inline!(
            " {} · {} · leader {} · {}",
            ks.keymaps().active_name(),
            keymap::Keymaps::os_name(),
            leader,
            ks.theme_name(),
        );
        let footer = if let Some(act) = ks.rebind() {
            format_inline!("● press a key to bind “{}” — Esc cancels", act.help())
        } else {
            "↑↓ select · r/⏎ rebind · x disable · c keymap · t theme · Esc close".into()
        };
        let keys = keymap::Action::shown().map(|a| format_inline!("{}", km.key_labels(a)));
        DrawerLabels {
            keys,
            header,
            footer,
        }
    });
    // Keep rows borrowed even when a user has mapped many alternatives.
    let actions = keymap::Action::shown();
    let rows: [_; keymap::Action::shown().len()] = std::array::from_fn(|i| {
        let action = actions[i];
        let keys = labels.keys[i].as_str();
        let state = if ks.rebind() == Some(action) {
            RowState::Capturing
        } else if i == ks.drawer_sel() {
            RowState::Selected
        } else if keys == "—" {
            RowState::Disabled
        } else {
            RowState::Normal
        };
        KeymapRow::delimited(action.help(), if keys == "—" { "" } else { keys }, " / ")
            .id(action.id())
            .state(state)
    });
    frame.render_widget(
        KeymapView::new(&rows)
            .header_str(&labels.header)
            .header_style(theme.heading())
            .footer_str(&labels.footer)
            .footer_style(if ks.rebind().is_some() {
                theme.accent_text()
            } else {
                theme.caption()
            })
            .separator("")
            .style(theme.body())
            .label_style(Style::new().fg(theme.text))
            .id_style(Style::new().fg(theme.dim))
            .key_style(Style::new().fg(theme.accent))
            .selected_style(theme.selection())
            .capturing_style(theme.accent_text())
            .disabled_style(Style::new().fg(theme.dim)),
        inner,
    );
}

/// The theme picker — the reusable [`rstui_theme::ThemePicker`] in a centred
/// [`Modal`]. The whole app is already painted in the highlighted theme
/// (live preview), so the modal frame previews it too.
fn view_theme_picker(ks: &KitchenSink, frame: &mut Frame<'_>, area: Rect) {
    let theme = ks.theme();
    let modal = Modal::new()
        .width(Constraint::Percentage(60))
        .height(Constraint::Percentage(70))
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title_str(" Theme picker ")
                .title_style(theme.heading()),
        )
        .style(theme.body())
        .backdrop_style(Style::new().fg(theme.dim));
    let inner = modal.inner(area);
    frame.render_widget(modal, area);
    frame.render_widget(
        rstui_theme::ThemePicker::new(ks.theme_picker())
            .title("Browse · preview live")
            .style(theme.body())
            .highlight_style(theme.selection()),
        inner,
    );
}

/// The quit-confirmation dialog — a real centred [`Modal`].
/// The opt-in DevTools performance overlay (`F12`) — a pure projection of
/// the app's caller-owned [`rstui_devtools::PerfMeter`], framed like the
/// other overlays. The meter is fed by the
/// [`DevToolsAdapter`](rstui_devtools::DevToolsAdapter) the live loop
/// installs (see `main`); here `view` only *reads* it (ADR 0018, ADR 0012
/// §P1).
fn view_devtools(ks: &KitchenSink, frame: &mut Frame<'_>, area: Rect) {
    let theme = ks.theme();
    frame.render_widget(
        rstui_devtools::DevTools::new(ks.perf())
            .tab(ks.devtools_tab())
            .block(
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .title_str(" DevTools · Tab/1–4 switch · F12/Esc close ")
                    .title_style(theme.heading()),
            )
            .style(theme.body()),
        area,
    );
}

fn view_quit_confirm(ks: &KitchenSink, frame: &mut Frame<'_>, area: Rect) {
    let theme = ks.theme();
    let modal = Modal::new()
        .block(
            Block::bordered()
                .border_type(BorderType::Double)
                .title_str(" Quit? ")
                .title_style(theme.heading()),
        )
        .style(theme.body())
        .backdrop_style(Style::new().fg(theme.dim));
    let inner = modal.inner(area);
    frame.render_widget(modal, area);
    frame.render_widget(
        Paragraph::plain("Leave the kitchen sink?")
            .style(theme.body())
            .centered(),
        inner,
    );
    if inner.height >= 3 {
        let prompt = Rect::new(inner.x, inner.bottom().saturating_sub(1), inner.width, 1);
        Line::render_spans(
            &[
                " y ".bold().fg(theme.base).bg(theme.err),
                "  Yes      ".fg(theme.dim),
                " n ".bold().fg(theme.base).bg(theme.accent),
                "  Stay".fg(theme.dim),
            ],
            prompt,
            frame.buffer_mut(),
            Style::new(),
        );
    }
}
