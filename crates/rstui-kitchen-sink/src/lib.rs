//! `rstui-kitchen-sink` — one fully interactive, multi-screen, full-colour
//! terminal app that exercises **every** widget in the rstui catalog with
//! live keyboard *and* mouse, and doubles as a deterministic
//! [`Harness`](rstui_runtime::Harness)-driven snapshot test of the whole
//! stack.
//!
//! It is the worked answer to "show me everything at once": the
//! [`Sidebar`](rstui_widgets::Sidebar) navigation rail, the
//! [`StatusBar`](rstui_widgets::StatusBar) footer, and the global
//! [`HelpOverlay`](rstui_widgets::HelpOverlay) /
//! [`CommandPalette`](rstui_widgets::CommandPalette) /
//! [`Drawer`](rstui_widgets::Drawer) / [`Modal`](rstui_widgets::Modal) /
//! [`Toast`](rstui_widgets::Toast) overlays are not *described* on a slide —
//! they *are* the chrome you drive, and each of the nine content screens
//! makes its widgets respond to the arrow keys, `Tab`, `Enter`, `Space`,
//! typing, the mouse, and the scroll wheel.
//!
//! Architecture is textbook rstui (ADR 0004): one Elm-style [`App`], all
//! state caller-owned on the [`KitchenSink`] model, every mutation funnelled
//! through [`update`](App::update), and [`view`](App::view) a pure projection.
//! The exact same `App` runs headless under
//! [`Harness`](rstui_runtime::Harness) in `cargo test` and live on a TTY
//! through [`rstui_crossterm::run_app`] from the binary.
//!
//! ```text
//! cargo run -p rstui-kitchen-sink
//! ```

pub(crate) mod chrome;
pub(crate) mod screens;
pub(crate) mod theme;

/// The keymap engine now lives in its own reusable crate (ADR 0015); this
/// alias keeps the existing `crate::keymap::…` paths working unchanged.
pub(crate) use rstui_keymap as keymap;

use std::cell::{Cell, RefCell};

use rstui_core::{
    Constraint, Event, KeyCode, KeyEvent, KeyModifiers, Layout, Margin, MouseButton,
    MouseEventKind, Position, Rect, Selection, Size, Style, TextEdit,
};
use rstui_runtime::{App, Cmd, Frame};
use rstui_widgets::ToastLevel;

use screens::{Screen, ScreenState};
use theme::{Mode, Theme};

/// App action: open the theme picker directly. A keymapped
/// [`Action::Custom`](keymap::Action::Custom) (default `Ctrl+T`), so it is a
/// real one-key shortcut from anywhere — not buried in the settings drawer —
/// and is remappable via a `RSTUI_KEYMAP` config like every other binding.
const THEME_PICK: keymap::Action = keymap::Action::Custom("ks.theme");

/// App action: toggle the live [`rstui_devtools::DevTools`] overlay
/// (ADR 0018) — per-phase frame cost, allocations, FPS, input→frame
/// latency. A keymapped [`Action::Custom`](keymap::Action::Custom)
/// (default `F12`, the browser DevTools idiom), remappable via
/// `RSTUI_KEYMAP` like every other binding.
const DEVTOOLS: keymap::Action = keymap::Action::Custom("ks.devtools");

/// One queued toast: its level, body, and the animation tick it was born on
/// (so [`update`](App::update) can expire it without a wall clock).
#[derive(Debug, Clone)]
pub(crate) struct Notice {
    /// The severity, which picks the toast colour.
    pub(crate) level: ToastLevel,
    /// The single-line body.
    pub(crate) body: rstui_core::InlineText,
    /// The [`KitchenSink::tick`] value when this notice was raised.
    pub(crate) born: u64,
}

/// Which floating layer, if any, is currently captured above the screen.
///
/// Each variant is one widget from the catalog shown in its *real* role
/// rather than as a static sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Overlay {
    /// Nothing floating; the screen has focus.
    #[default]
    None,
    /// The global [`HelpOverlay`](rstui_widgets::HelpOverlay) (`?`).
    Help,
    /// The global [`CommandPalette`](rstui_widgets::CommandPalette) (`:`).
    Palette,
    /// The settings [`Drawer`](rstui_widgets::Drawer) (`g`).
    Drawer,
    /// The reusable [`rstui_theme::ThemePicker`] — browse every
    /// gpui-component theme with live preview (`p` from the drawer).
    ThemePicker,
    /// The quit-confirmation [`Modal`](rstui_widgets::Modal) (`q` / `Esc`).
    QuitConfirm,
    /// The opt-in [`rstui_devtools::DevTools`] performance overlay
    /// (`F12`); `Tab`/`1`–`4` switch tabs, `Esc`/`F12` close.
    DevTools,
}

/// Which half of the shell the keyboard drives. `Tab` flips it; the focused
/// half draws an accent border.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Pane {
    /// The navigation rail owns the arrows / `Enter`.
    #[default]
    Sidebar,
    /// The active screen owns the arrows / `Enter` / typing.
    Content,
}

/// Every input intent the shell understands. [`on_event`](App::on_event)
/// maps a terminal [`Event`] to one of these; [`update`](App::update) is the
/// single place any of them mutates state.
#[derive(Debug, Clone)]
pub enum Msg {
    /// The animation clock advanced one frame.
    Tick,
    /// The terminal was resized; hit-testing must follow the reflow.
    Resized(Size),
    /// A key was pressed (code + modifiers), routed by `update`.
    Key(KeyCode, KeyModifiers),
    /// Left button pressed at this cell — starts a text selection and is the
    /// first half of a click (the click acts on [`MouseUp`](Self::MouseUp)).
    MouseDown(Position),
    /// The pointer moved with the left button held — extends the selection.
    MouseDrag(Position),
    /// Left button released here — finalises a drag-selection (copy) or, if
    /// there was no drag, routes the click.
    MouseUp(Position),
    /// Focus was lost while the pointer was held. Discard the gesture.
    CancelPointer,
    /// The scroll wheel moved (`up`) at this cell.
    Scroll {
        /// `true` for wheel-up / scroll-back.
        up: bool,
        /// Where the pointer was, so the right pane scrolls.
        at: Position,
    },
    /// A bracketed paste delivered this text in one chunk.
    Paste(String),
    /// Stop the program.
    Quit,
}

/// The shell rectangles the last [`view`](App::view) actually drew into.
///
/// Hit-testing must use *what was rendered*, never a guessed terminal size:
/// a real terminal does not always send an initial `Resize`, so deriving the
/// layout from a seed size makes every click land in the wrong place. `view`
/// records the true geometry here each frame and the click/scroll reducer
/// reads it back, so what the user sees and what a click selects can never
/// drift.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ShellGeom {
    /// Full area used by the overlay layer.
    area: Rect,
    /// The navigation rail rect.
    pub(crate) sidebar: Rect,
    /// The active screen's drawable rect (inside its frame border).
    pub(crate) content: Rect,
}

#[derive(Debug, PartialEq, Eq)]
struct BodyKey {
    panel: (u64, Screen, usize, Pane, Theme, bool),
    cards: Option<screens::board::CardLayout>,
}

/// The whole application: the active screen, navigation + focus state, the
/// animation clock, the live toast queue, and every screen's interactive
/// model. All of it is plain caller-owned data — widgets only ever read it.
pub struct KitchenSink {
    /// The geometry the last frame drew, captured by `view` for hit-testing.
    geom: Cell<ShellGeom>,
    /// The screen the sidebar has selected.
    screen: Screen,
    /// Prepared once from the screen registry and borrowed on each redraw.
    sidebar_items: Vec<rstui_widgets::SidebarItem<'static>>,
    rail_title: rstui_core::Line<'static>,
    screen_titles: Vec<rstui_core::Line<'static>>,
    header_text: RefCell<String>,
    footer: RefCell<Option<chrome::Footer>>,
    // Keep one opaque layer for the active panel and navigation rail.
    // The clock, selections and floating overlays live outside it.
    content_revision: u64,
    // The slot cleared by the last state change. Only reusable on top
    // of the immediately preceding revision of the same calendar panel.
    day_repair: Option<Rect>,
    content_cache: rstui_core::WidgetCache<BodyKey>,
    /// The sidebar cursor (may differ from [`screen`](Self::screen) until
    /// `Enter`).
    nav: usize,
    /// Which half of the shell the keyboard drives.
    pane: Pane,
    /// The floating layer, if any.
    overlay: Overlay,
    /// The monotonically increasing animation frame counter (spinners,
    /// skeleton shimmer, the header clock, toast expiry).
    tick: u64,
    /// The active colour palette.
    theme: Theme,
    /// The active theme's display name (the built-in `rstui Dark`/`Light`,
    /// or a gpui-component theme picked via `RSTUI_THEME`). Shown in the
    /// settings drawer so the live colour source is always visible.
    theme_name: String,
    /// The reusable theme-picker state (catalogue + highlight + filter),
    /// driven while [`Overlay::ThemePicker`] is open.
    theme_picker: rstui_theme::ThemePickerState,
    /// The `(palette, name)` to restore if the picker is cancelled with
    /// `Esc` (so live preview never permanently changes the theme).
    theme_restore: Option<(Theme, String)>,
    /// The live toast queue; [`update`](App::update) expires old entries.
    notices: Vec<Notice>,
    // Prepared labels live only until their underlying settings change.
    overlay_labels: chrome::OverlayLabels,
    /// Display labels, independent of the query and the palette's theme.
    palette_labels: std::cell::OnceCell<Vec<rstui_core::Line<'static>>>,
    /// The command-palette query buffer (a real editable [`TextEdit`]).
    palette_query: TextEdit,
    /// The command-palette keyboard cursor.
    palette_row: usize,
    /// Every screen's interactive state.
    screens: ScreenState,
    /// The caller-owned text selection (ADR 0012 §P1): `update` mutates it
    /// from the mouse, `view` projects it as a highlight and reads it back
    /// with [`rstui_core::SelectionSpan::copy_into`]. Coordinates are content-buffer cells.
    selection: Selection,
    /// Layout in which the left button went down, while it is held.
    press: Option<Rect>,
    /// Whether the pointer moved since [`press`](Self::press) (a drag, not a
    /// click) — decides copy-vs-click on release.
    drag_moved: bool,
    /// The active screen claimed this press as a pointer gesture (e.g. the
    /// board's card drag), so the drag/release route to it, not to the
    /// text-selection machinery.
    screen_drag: bool,
    /// The text the current selection covers, recomputed by `view` from the
    /// rendered cells (interior-mutable so the pure `view` can fill it; read
    /// by the copy path on release). The framework-pure analogue of a
    /// clipboard read.
    selected: RefCell<String>,
    /// The container rect the in-progress selection is confined to (the
    /// text panel the press landed in). A drag is clamped to this and the
    /// extraction/highlight is restricted to it, so a selection never
    /// crosses into a neighbouring panel or the chrome.
    sel_region: Cell<Option<Rect>>,
    /// The in-app clipboard: the last text copied or cut. `Ctrl+V` pastes
    /// this into the focused editable (the OS clipboard is also set via
    /// OSC 52, and the terminal's own paste arrives as [`Event::Paste`]).
    clipboard: String,
    /// The customisable keymap registry (multiple maps, per-OS, overrides,
    /// leader sequences). Every key event is resolved through this.
    keymaps: keymap::Keymaps,
    /// The selected action row in the settings drawer's keymap table.
    drawer_sel: usize,
    drawer_width: u16,
    // Restore the preferred width, even if it was clipped on screen.
    drawer_drag: Option<(rstui_widgets::ResizeDrag, u16)>,
    /// `Some(action)` while the drawer is capturing a key to rebind it to —
    /// the next key press becomes that action's new binding.
    rebind: Option<keymap::Action>,
    /// Live render-rate meter (the reusable [`rstui_widgets::FpsMeter`]),
    /// sampled once per frame in `view` and shown in the header so the app's
    /// performance is always visible.
    fps: rstui_widgets::FpsMeter,
    /// Caller-owned per-frame perf history (the ADR-0012 §P1 meter,
    /// ADR 0018). The live loop's [`rstui_devtools::DevToolsAdapter`]
    /// writes it each frame; the [`Overlay::DevTools`] overlay reads it.
    /// Behind `Rc` so the observer and `view` can share it.
    perf: std::rc::Rc<rstui_devtools::PerfMeter>,
    /// Which DevTools tab (0..4) the overlay shows — caller-owned state
    /// the overlay only reads (ADR 0012 §P1).
    devtools_tab: usize,
}

impl KitchenSink {
    /// Labels in the same order as the interactive sidebar.
    pub fn screen_labels() -> impl Iterator<Item = &'static str> {
        Screen::ALL.into_iter().map(Screen::label)
    }

    /// Label of the visible content, independent of sidebar focus.
    #[must_use]
    pub fn active_screen(&self) -> &'static str {
        self.screen.label()
    }

    /// The app at startup `size`: the welcome screen, sidebar focused, the
    /// dark palette, no overlays, an empty toast queue.
    #[must_use]
    pub fn new(size: Size) -> Self {
        Self {
            // A best-effort seed; `view` overwrites it with the real
            // geometry on the very first frame (before any click).
            geom: Cell::new(Self::compute_geom(Rect::from_size(size))),
            screen: Screen::Welcome,
            sidebar_items: chrome::sidebar_items(),
            rail_title: " Screens ".into(),
            screen_titles: Screen::ALL
                .iter()
                .map(|s| rstui_core::Line::from(format!(" {}  ", s.label())))
                .collect(),
            header_text: RefCell::new(String::with_capacity(64)),
            footer: RefCell::new(None),
            content_revision: 0,
            day_repair: None,
            content_cache: rstui_core::WidgetCache::new(),
            nav: 0,
            pane: Pane::Sidebar,
            overlay: Overlay::None,
            tick: 0,
            theme: Theme::new(Mode::Dark),
            theme_name: format!("rstui {}", Mode::Dark.label()),
            theme_picker: rstui_theme::ThemePickerState::new(),
            theme_restore: None,
            notices: Vec::with_capacity(4),
            overlay_labels: chrome::OverlayLabels::default(),
            palette_labels: std::cell::OnceCell::new(),
            palette_query: TextEdit::new(),
            palette_row: 0,
            screens: ScreenState::new(),
            selection: Selection::new(),
            press: None,
            drag_moved: false,
            screen_drag: false,
            selected: RefCell::new(String::new()),
            sel_region: Cell::new(None),
            clipboard: String::new(),
            keymaps: {
                // Add the app's custom actions (Ctrl+T → theme picker,
                // F12 → DevTools) to every built-in map, so they resolve
                // like any binding and a user keymap file can remap
                // `ks.theme` / `ks.devtools`.
                let mut k = keymap::Keymaps::new();
                k.bind(THEME_PICK, "ctrl+t");
                k.bind(DEVTOOLS, "f12");
                // A focused text screen is a `Capture::Text` context
                // (ADR 0020): while it is active every bare key is raw
                // input (`q` types `q`) and only these explicit chords
                // still fire — replacing the old `!ctrl && Char(_)`
                // heuristic with the engine model.
                k.register_context("text", keymap::Capture::Text);
                k.bind_in("text", keymap::Action::Copy, "ctrl+c, cmd+c");
                k.bind_in("text", keymap::Action::Cut, "ctrl+x, cmd+x");
                k.bind_in("text", keymap::Action::Paste, "ctrl+v, cmd+v");
                // The command palette must be reachable even from a
                // text-entry/editor screen — otherwise `:` types into the
                // buffer and the screen traps you (no deterministic way
                // back to global navigation). `Ctrl/Cmd+K` is the
                // non-char chord the footer already advertises (`⌘K
                // palette`); binding it in the text context makes that
                // promise true everywhere, with one key, no `Tab` dance.
                k.bind_in("text", keymap::Action::Palette, "ctrl+k, cmd+k");
                k
            },
            drawer_sel: 0,
            drawer_width: 36,
            drawer_drag: None,
            rebind: None,
            fps: rstui_widgets::FpsMeter::new(),
            perf: std::rc::Rc::new(
                rstui_devtools::PerfMeter::with_capacity(240).with_input_history(256),
            ),
            devtools_tab: 0,
        }
    }

    /// Skin the whole app with a theme: either a built-in gpui-component
    /// theme by name (any of [`rstui_theme::Theme::all`], case-insensitive)
    /// **or a path to your own `ThemeSet` JSON file** — so users theme the
    /// app without rebuilding. An unknown name or unreadable/invalid file
    /// keeps the built-in default (a typo never leaves a blank screen). This
    /// is the one seam `RSTUI_THEME` flows through, so every screen reskins
    /// for free.
    #[must_use]
    pub fn with_theme(mut self, name_or_path: &str) -> Self {
        self.overlay_labels = chrome::OverlayLabels::default();
        // A path (exists on disk) → user's own theme file; pick its default
        // theme, else the first. Otherwise treat it as a built-in name.
        let picked = if std::path::Path::new(name_or_path).is_file() {
            rstui_theme::Theme::from_set_file(name_or_path)
                .ok()
                .and_then(|themes| {
                    themes
                        .iter()
                        .find(|t| t.is_default)
                        .or_else(|| themes.first())
                        .cloned()
                })
        } else {
            rstui_theme::Theme::by_name(name_or_path)
        };
        if let Some(t) = picked {
            self.set_theme(Theme::from_palette(&t.palette));
            self.theme_name = t.name;
        }
        self
    }

    /// Apply a previously picker-saved theme ([`rstui_theme::Theme::write_choice`])
    /// if one exists. `main.rs` calls this when `RSTUI_THEME` is unset, so a
    /// theme chosen in the in-app picker survives a restart.
    #[must_use]
    pub fn load_saved_theme(self) -> Self {
        match rstui_theme::Theme::read_choice(Self::theme_config_path()) {
            Some(t) => self.with_theme(&t.name),
            None => self,
        }
    }

    /// Where the in-app picker persists the chosen theme name
    /// (`$XDG_CONFIG_HOME` or `~/.config` → `rstui/kitchen-sink.theme`).
    fn theme_config_path() -> std::path::PathBuf {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config"))
            })
            .unwrap_or_else(|| std::path::PathBuf::from(".rstui"));
        base.join("rstui").join("kitchen-sink.theme")
    }

    fn set_theme(&mut self, theme: Theme) {
        self.screens.calendar.set_theme(&theme);
        self.theme = theme;
    }

    /// Live-preview the highlighted picker theme by applying its palette to
    /// the whole app (the `Esc` path restores the pre-picker palette from
    /// [`theme_restore`](Self::theme_restore)).
    fn preview_picked(&mut self) {
        let pick = self
            .theme_picker
            .selected_theme()
            .map(|t| (Theme::from_palette(&t.palette), t.name.clone()));
        if let Some((theme, name)) = pick {
            self.set_theme(theme);
            self.theme_name = name;
        }
    }

    /// Apply a user keymap choice: either the **name** of a built-in map
    /// ([`keymap::Keymaps::map_names`] — `Default`/`Vim`/`Leader`,
    /// case-insensitive) **or a path to a keymap config file** (`id = keys`
    /// lines; see `docs/keymaps.md`). An unknown name or unreadable/invalid
    /// file keeps the defaults — a typo never breaks your keys. This is the
    /// one seam `RSTUI_KEYMAP` flows through, mirroring [`Self::with_theme`],
    /// so users remap or switch keymaps without rebuilding and without the
    /// in-app drawer.
    #[must_use]
    pub fn with_keymap(mut self, name_or_path: &str) -> Self {
        self.overlay_labels = chrome::OverlayLabels::default();
        if std::path::Path::new(name_or_path).is_file() {
            if let Ok(text) = std::fs::read_to_string(name_or_path) {
                self.edit_keymap().load_overrides(&text);
            }
        } else {
            self.edit_keymap().set_active(name_or_path);
        }
        self
    }

    /// Raise a toast that will live ~40 ticks.
    pub(crate) fn notify(&mut self, level: ToastLevel, body: impl Into<rstui_core::InlineText>) {
        // Only four notices are visible. Older ones also expire first.
        if self.notices.len() == 4 {
            self.notices.remove(0);
        }
        self.notices.push(Notice {
            level,
            body: body.into(),
            born: self.tick,
        });
    }

    /// The header / body / footer rows for the whole screen.
    fn shell_rows(area: Rect) -> [Rect; 3] {
        Layout::vertical([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
        ])
        .areas(area)
    }

    /// The sidebar / content split of the body row.
    fn body_split(body: Rect) -> [Rect; 2] {
        Layout::horizontal([Constraint::Length(22), Constraint::Fill(1)]).areas(body)
    }

    /// The shell geometry for a whole-screen `area` — the single source the
    /// renderer (`view`) and the hit-test (`update`) both go through, so they
    /// cannot disagree.
    fn compute_geom(area: Rect) -> ShellGeom {
        let [_, body, _] = Self::shell_rows(area);
        let [sidebar, content_outer] = Self::body_split(body);
        ShellGeom {
            area,
            sidebar,
            // Mirror the one-cell rounded frame `chrome::view_content` draws
            // (`Block::bordered().inner()` == a 1-cell margin, no padding).
            content: content_outer.inner(Margin::new(1, 1)),
        }
    }

    /// The navigation rail rect the last frame actually rendered.
    fn sidebar_rect(&self) -> Rect {
        self.geom.get().sidebar
    }

    /// The active screen's drawable rect the last frame actually rendered.
    fn content_rect(&self) -> Rect {
        self.geom.get().content
    }

    /// Drops the selection *and* the container it was confined to, so the
    /// two never drift (every place a selection ends goes through here).
    fn clear_selection(&mut self) {
        self.selection.clear();
        self.sel_region.set(None);
    }

    /// Puts `text` on the in-app clipboard *and* the host clipboard (OSC 52,
    /// best-effort), and toasts what happened. `verb` is "Copied" or "Cut".
    fn do_copy(&mut self, verb: &str) {
        let text = self.selected.get_mut();
        if text.is_empty() {
            return;
        }
        let n = text.chars().count();
        let to_os = rstui_crossterm::clipboard::Osc52::Direct
            .copy(text)
            .unwrap_or(false);
        self.clipboard.clone_from(text);
        let where_ = if to_os {
            "clipboard"
        } else {
            "in-app clipboard"
        };
        self.notify(ToastLevel::Success, format!("{verb} {n} chars → {where_}"));
    }

    /// Pastes the in-app clipboard into whatever editable currently has
    /// focus (the same sink the terminal's own paste reaches).
    fn paste_clipboard(&mut self) {
        if self.clipboard.is_empty() {
            return;
        }
        let text = &self.clipboard;
        if self.overlay == Overlay::Palette {
            self.palette_row = 0;
            self.palette_query.insert_str(text);
        } else if self.overlay == Overlay::None && self.pane == Pane::Content {
            self.screens.on_paste(self.screen, text);
        }
    }

    /// Performs a resolved keymap [`Action`](keymap::Action). The single
    /// place a shell binding takes effect, so every keymap (and any user
    /// remap) routes through one switch.
    fn do_action(&mut self, action: keymap::Action) -> Cmd<Msg> {
        use keymap::Action;
        match action {
            Action::Quit => self.overlay = Overlay::QuitConfirm,
            Action::Help => self.overlay = Overlay::Help,
            Action::Palette => {
                self.overlay = Overlay::Palette;
                self.palette_query.clear();
                self.palette_row = 0;
            }
            Action::Drawer => {
                self.overlay = Overlay::Drawer;
                self.drawer_sel = 0;
            }
            Action::FocusToggle => {
                self.pane = match self.pane {
                    Pane::Sidebar => Pane::Content,
                    Pane::Content => Pane::Sidebar,
                };
            }
            Action::Goto(n) => {
                let idx = usize::from(n.saturating_sub(1));
                if idx < Screen::ALL.len() {
                    self.nav = idx;
                    self.open_selected();
                }
            }
            Action::CycleKeymap => {
                let name = self.edit_keymap().cycle();
                self.notify(ToastLevel::Info, format!("Keymap → {name}"));
            }
            Action::Copy => {
                if self.selection.is_empty() {
                    // Nothing selected → Ctrl+C keeps its quit meaning.
                    return Cmd::quit();
                }
                self.do_copy("Copied");
            }
            Action::Cut => {
                if !self.selection.is_empty() {
                    let cut = self.screens.cut(self.screen, self.selected.get_mut());
                    self.do_copy(if cut { "Cut" } else { "Copied" });
                    self.clear_selection();
                }
            }
            Action::Paste => self.paste_clipboard(),
            // The one app-specific action: open the theme picker directly
            // (its `Esc` restores the pre-picker palette via `theme_restore`).
            THEME_PICK => {
                self.theme_restore = Some((self.theme, self.theme_name.clone()));
                self.overlay = Overlay::ThemePicker;
            }
            // Toggle the live DevTools overlay (the browser `F12` idiom):
            // pressing it again closes it.
            DEVTOOLS => {
                self.overlay = if self.overlay == Overlay::DevTools {
                    Overlay::None
                } else {
                    Overlay::DevTools
                };
            }
            // Any other engine `Custom` is a no-op for this app.
            Action::Custom(_) => {}
        }
        Cmd::none()
    }

    /// Routes a completed click (a mouse-up with no intervening drag):
    /// dismiss a passive overlay, pick a rail row, or hand the active screen
    /// its click — the same routing the old single `Click` message did.
    fn route_click(&mut self, pos: Position) {
        if self.overlay != Overlay::None {
            if matches!(
                self.overlay,
                Overlay::Help | Overlay::QuitConfirm | Overlay::DevTools
            ) {
                self.overlay = Overlay::None;
            }
            return;
        }
        let sidebar = self.sidebar_rect();
        if sidebar.contains(pos) {
            let inner_rows = sidebar.height.saturating_sub(2);
            let offset = Screen::sidebar_offset(self.nav, inner_rows);
            let row = pos.y.saturating_sub(sidebar.y + 1) as usize;
            if let Some(i) = Screen::screen_at_row(row, offset) {
                self.nav = i;
                self.open_selected();
            }
        } else {
            let content = self.content_rect();
            if content.contains(pos) {
                self.pane = Pane::Content;
                let out = self.screens.on_click(self.screen, pos, content);
                if let Some((level, body)) = out.toast {
                    self.notify(level, body);
                }
            }
        }
    }

    /// Move the sidebar cursor by `delta`, clamped to the screen list.
    fn step_nav(&mut self, delta: isize) {
        let last = Screen::ALL.len() as isize - 1;
        let next = (self.nav as isize + delta).clamp(0, last);
        self.nav = next as usize;
    }

    /// Commit the sidebar cursor: switch screens and hand focus to content.
    fn open_selected(&mut self) {
        self.screen = Screen::ALL[self.nav];
        match self.screen {
            Screen::A2ui => self.screens.a2ui.prepare(),
            Screen::JsonRender => self.screens.json_render.prepare(),
            _ => {}
        }
        self.pane = Pane::Content;
    }

    /// Handle a key while an overlay is captured. Returns the follow-up
    /// command (only ever `quit` or `none`).
    fn key_in_overlay(&mut self, code: KeyCode) -> Cmd<Msg> {
        match self.overlay {
            Overlay::QuitConfirm => match code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => return Cmd::quit(),
                _ => self.overlay = Overlay::None,
            },
            Overlay::Palette => match code {
                KeyCode::Esc => {
                    self.overlay = Overlay::None;
                }
                KeyCode::Up => self.palette_row = self.palette_row.saturating_sub(1),
                KeyCode::Down => {
                    self.palette_row = (self.palette_row + 1).min(
                        chrome::palette_matches(&self.palette_query)
                            .count()
                            .saturating_sub(1),
                    );
                }
                KeyCode::Enter => {
                    let selected =
                        chrome::palette_matches(&self.palette_query).nth(self.palette_row);
                    if let Some(idx) = selected {
                        self.nav = idx;
                        self.open_selected();
                    }
                    self.overlay = Overlay::None;
                    self.palette_query.clear();
                    self.palette_row = 0;
                }
                KeyCode::Backspace => {
                    self.palette_query.delete_backward();
                    self.palette_row = 0;
                }
                KeyCode::Char(c) => {
                    self.palette_query.insert_char(c);
                    self.palette_row = 0;
                }
                _ => {}
            },
            Overlay::Drawer => {
                let shown = keymap::Action::shown();
                match code {
                    KeyCode::Esc | KeyCode::Char('g') => self.overlay = Overlay::None,
                    KeyCode::Char('t') | KeyCode::Char(' ') => {
                        self.set_theme(Theme::new(self.theme.mode.toggled()));
                        self.theme_name = format!("rstui {}", self.theme.mode.label());
                    }
                    KeyCode::Char('p') => {
                        // Open the reusable theme picker; remember the
                        // current palette so Esc can restore it.
                        self.theme_restore = Some((self.theme, self.theme_name.clone()));
                        self.overlay = Overlay::ThemePicker;
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.drawer_sel = self.drawer_sel.saturating_sub(1);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.drawer_sel = (self.drawer_sel + 1).min(shown.len() - 1);
                    }
                    KeyCode::Char('c') => {
                        let name = self.edit_keymap().cycle();
                        self.notify(ToastLevel::Info, format!("Keymap → {name}"));
                    }
                    KeyCode::Char('r') | KeyCode::Enter => {
                        // Arm capture: the next key (handled in `Msg::Key`)
                        // becomes this action's binding.
                        let act = shown[self.drawer_sel.min(shown.len() - 1)];
                        self.rebind = Some(act);
                        self.notify(
                            ToastLevel::Info,
                            format!("Press a key to bind “{}” (Esc cancels)", act.help()),
                        );
                    }
                    KeyCode::Char('x') => {
                        let act = shown[self.drawer_sel.min(shown.len() - 1)];
                        self.edit_keymap().set_override(act, "none");
                        self.notify(ToastLevel::Warning, format!("Disabled “{}”", act.help()));
                    }
                    _ => {}
                }
            }
            Overlay::ThemePicker => match code {
                KeyCode::Esc => {
                    // Cancel: restore the palette we had before opening.
                    if let Some((t, n)) = self.theme_restore.take() {
                        self.set_theme(t);
                        self.theme_name = n;
                    }
                    self.overlay = Overlay::None;
                }
                KeyCode::Enter => {
                    // Apply the highlighted theme (covers "Enter without
                    // navigating first") and persist it for next run.
                    self.preview_picked();
                    if self.theme_picker.selected_theme().is_some() {
                        let name = self.theme_name.clone();
                        let _ = rstui_theme::Theme::write_choice(Self::theme_config_path(), &name);
                        self.notify(ToastLevel::Info, format!("Theme saved → {name}"));
                    }
                    self.theme_restore = None;
                    self.overlay = Overlay::None;
                }
                KeyCode::Up => {
                    self.theme_picker.prev();
                    self.preview_picked();
                }
                KeyCode::Down => {
                    self.theme_picker.next();
                    self.preview_picked();
                }
                KeyCode::Backspace => {
                    self.theme_picker.pop_filter();
                    self.preview_picked();
                }
                KeyCode::Char(c) => {
                    self.theme_picker.push_filter(c);
                    self.preview_picked();
                }
                _ => {}
            },
            Overlay::Help => {
                // The help overlay is the universal "I'm lost" affordance,
                // so it doubles as the discoverable gateway into the keymap
                // editor: `k` (consistent across all three apps) opens it;
                // any other key just dismisses the cheat-sheet.
                if code == KeyCode::Char('k') {
                    return self.do_action(keymap::Action::Drawer);
                }
                self.overlay = Overlay::None;
            }
            Overlay::DevTools => match code {
                KeyCode::Esc | KeyCode::F(12) => self.overlay = Overlay::None,
                KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') => {
                    self.devtools_tab = (self.devtools_tab + 1) % 4;
                }
                KeyCode::Left | KeyCode::Char('h') => {
                    self.devtools_tab = (self.devtools_tab + 3) % 4;
                }
                KeyCode::Char(c @ '1'..='4') => {
                    self.devtools_tab = c as usize - '1' as usize;
                }
                _ => {}
            },
            Overlay::None => {}
        }
        Cmd::none()
    }
}

impl App for KitchenSink {
    type Message = Msg;

    fn tick_rate(&self) -> Option<std::time::Duration> {
        // ~8 fps: enough for the spinner / shimmer / clock, cheap on a TTY.
        Some(std::time::Duration::from_millis(120))
    }

    fn on_tick(&self) -> Option<Msg> {
        Some(Msg::Tick)
    }

    fn on_event(&self, event: Event) -> Option<Msg> {
        match event {
            Event::Resize(size) => Some(Msg::Resized(size)),
            Event::Paste(text) => Some(Msg::Paste(text)),
            Event::Mouse(m) => match m.kind {
                MouseEventKind::Down(MouseButton::Left) => Some(Msg::MouseDown(m.position)),
                MouseEventKind::Drag(MouseButton::Left) => Some(Msg::MouseDrag(m.position)),
                MouseEventKind::Up(MouseButton::Left) => Some(Msg::MouseUp(m.position)),
                MouseEventKind::ScrollUp => Some(Msg::Scroll {
                    up: true,
                    at: m.position,
                }),
                MouseEventKind::ScrollDown => Some(Msg::Scroll {
                    up: false,
                    at: m.position,
                }),
                _ => None,
            },
            Event::Key(_) => {
                // Clipboard chords (Ctrl+C/X/V) are decided in `update`,
                // where the selection/focus state is known — Ctrl+C only
                // quits when there is *nothing* selected.
                let key = event.as_key_press()?;
                Some(Msg::Key(key.code, key.modifiers))
            }
            Event::FocusLost if self.press.is_some() => Some(Msg::CancelPointer),
            Event::FocusGained | Event::FocusLost => None,
        }
    }

    fn update(&mut self, message: Msg) -> Cmd<Msg> {
        // A draw triggered by a tick can see the new terminal dimensions
        // before the resize event. Never deliver a release in that gap.
        if self.press.is_some_and(|area| area != self.geom.get().area) {
            if self.screen_drag {
                self.screens.cancel_drag(self.screen);
                self.screen_drag = false;
            }
            if let Some((_, previous)) = self.drawer_drag.take() {
                self.drawer_width = previous;
            }
            self.clear_selection();
            self.press = None;
            self.drag_moved = false;
        }
        // Selection and drag feedback are overlays. Keep the panel drawn
        // on press until release while the pointer moves.
        let overlay_drag = matches!(message, Msg::MouseDown(_) | Msg::MouseDrag(_))
            && (!self.screen_drag
                || matches!(
                    self.screen,
                    Screen::Board | Screen::Calendar | Screen::DataGrid
                ));
        let palette_edit =
            self.overlay == Overlay::Palette && matches!(message, Msg::Key(..) | Msg::Paste(_));
        let drawer_release = self.drawer_drag.is_some() && matches!(message, Msg::MouseUp(_));
        if !overlay_drag && !palette_edit && !drawer_release && !matches!(message, Msg::Tick) {
            self.content_revision = self.content_revision.wrapping_add(1);
            self.day_repair = match message {
                Msg::MouseUp(pos) if self.screen == Screen::Calendar && self.screen_drag => self
                    .screens
                    .calendar
                    .previous_slot(pos, self.content_rect()),
                _ => None,
            };
            self.overlay_labels = chrome::OverlayLabels::default();
        }
        // The drawer consumes its own pointer stream ahead of the page.
        // A key or focus change cancels the resize without closing it.
        if let Some((drag, previous)) = self.drawer_drag {
            match message {
                Msg::MouseDrag(pos) | Msg::MouseUp(pos) => {
                    self.drawer_width = drag.size_at(pos);
                    if drawer_release {
                        self.drawer_drag = None;
                        self.press = None;
                    }
                    return Cmd::none();
                }
                Msg::Tick => {}
                _ => {
                    self.drawer_width = previous;
                    self.drawer_drag = None;
                    self.press = None;
                    if matches!(message, Msg::Key(KeyCode::Esc, _)) {
                        return Cmd::none();
                    }
                }
            }
        }
        // Never deliver a release to a new screen, to a card displaced
        // by a key, or to a target from a stale layout. Escape cancels
        // instead of also operating on the underlying screen.
        if self.screen_drag && !matches!(message, Msg::Tick | Msg::MouseDrag(_) | Msg::MouseUp(_)) {
            self.screens.cancel_drag(self.screen);
            self.press = None;
            self.screen_drag = false;
            self.drag_moved = false;
            if matches!(message, Msg::Key(KeyCode::Esc, _)) {
                return Cmd::none();
            }
        }
        match message {
            Msg::CancelPointer => {
                self.clear_selection();
                self.press = None;
                self.drag_moved = false;
            }
            Msg::Quit => return Cmd::quit(),
            Msg::Tick => {
                self.tick = self.tick.wrapping_add(1);
                let now = self.tick;
                // Toasts live ~40 frames (~5s at 8fps).
                if self
                    .notices
                    .first()
                    .is_some_and(|n| now.saturating_sub(n.born) >= 40)
                {
                    self.notices.retain(|n| now.saturating_sub(n.born) < 40);
                }
                // Drop a stale leader prefix so its armed hint doesn't
                // linger. `now` is a frame counter; the keymap clock is
                // honest milliseconds (~125 ms/frame at this 8 fps loop),
                // so the 2 s Leader timeout is real time, not a frame
                // count. This app already animates (spinners/clock) — the
                // keymap does *not* require the loop; it just reuses it.
                self.keymaps.expire(now.saturating_mul(125));
            }
            // No-op: `view` recaptures the true geometry from the resized
            // frame, so hit-testing follows the reflow automatically.
            Msg::Resized(_) => {}
            Msg::Paste(text) => {
                if self.overlay == Overlay::Palette {
                    self.palette_row = 0;
                    self.palette_query.insert_str(&text);
                } else if self.pane == Pane::Content {
                    self.screens.on_paste(self.screen, &text);
                }
            }
            Msg::Key(code, mods) => {
                use keymap::Action;
                // Interactive re-bind capture (the settings drawer armed it):
                // the very next key becomes that action's binding; `Esc`
                // cancels. Short-circuits the whole keymap.
                if let Some(act) = self.rebind.take() {
                    if code == KeyCode::Esc {
                        self.notify(ToastLevel::Info, "Rebind cancelled");
                    } else {
                        let chord = keymap::Chord::from_event(&KeyEvent::new(code, mods));
                        self.edit_keymap().set_override(act, chord.spec());
                        self.notify(
                            ToastLevel::Success,
                            format!("Bound {} → {}", act.help(), chord.display()),
                        );
                    }
                    return Cmd::none();
                }
                // A focused text screen is the `Capture::Text` "text"
                // context (ADR 0020): activate it so the keymap itself
                // decides "command vs raw text" — replacing the old
                // `!ctrl && Char(_)` heuristic. Overlays keep their own
                // raw path (the palette/drawer own their keys), so the
                // context is only the *screen* text-entry case.
                let text_screen = self.overlay == Overlay::None
                    && self.pane == Pane::Content
                    && self.screen.is_text_entry();
                // Bare Tab still resolves through the active keymap in a text
                // pane unless a field editor owns focus traversal itself.
                let shell_tab = code == KeyCode::Tab
                    && mods == KeyModifiers::NONE
                    && !(self.screen == Screen::Calendar && self.screens.calendar.editing());
                self.keymaps
                    .set_context((text_screen && !shell_tab).then_some("text"));

                // Resolve through the *active* keymap + context (this also
                // advances the leader-sequence state machine). The kitchen
                // sink keeps raw `resolve` (not the one-call `dispatch`)
                // because it must peek the action — a clipboard chord
                // fires even while an overlay is up. Clock is honest ms
                // (~125 ms/frame); `dispatch` is the simple path others use.
                let now_ms = self.tick.saturating_mul(125);
                let action = self.keymaps.resolve(&KeyEvent::new(code, mods), now_ms);
                let clip = matches!(action, Some(Action::Copy | Action::Cut | Action::Paste));

                // While an overlay is captured, only the clipboard actions
                // act; everything else is the overlay's own raw input
                // (palette typing, drawer keys, …).
                if self.overlay != Overlay::None {
                    if clip {
                        return self.do_action(action.unwrap());
                    }
                    return self.key_in_overlay(code);
                }
                // Clipboard chords act on every screen (in the text context
                // they are the only binds that resolve; elsewhere they are
                // global and never a typed character).
                if clip {
                    return self.do_action(action.unwrap());
                }
                // In a text screen the keymap returned no command for this
                // key (the `Capture::Text` context made it raw), so a
                // printable char *types* — `q`/`:`/a digit included.
                // Non-char keys (arrows/Enter) still fall to screen routing.
                if text_screen && action.is_none() && matches!(code, KeyCode::Char(_)) {
                    let out = self.screens.on_key(self.screen, code, self.tick);
                    if let Some((level, body)) = out.toast {
                        self.notify(level, body);
                    }
                    return Cmd::none();
                }
                // A resolved shell action.
                if let Some(a) = action {
                    self.clear_selection();
                    return self.do_action(a);
                }
                // A leader/prefix was just armed — swallow this key and wait
                // for the rest of the sequence.
                if self.keymaps.armed() {
                    return Cmd::none();
                }
                // Unbound by the keymap: raw rail / screen routing
                // (arrows, Enter, hjkl, PageUp, typing into a field, …).
                self.clear_selection();
                match self.pane {
                    Pane::Sidebar => match code {
                        KeyCode::Up | KeyCode::Char('k') => self.step_nav(-1),
                        KeyCode::Down | KeyCode::Char('j') => self.step_nav(1),
                        KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                            self.open_selected()
                        }
                        _ => {}
                    },
                    Pane::Content => {
                        if code == KeyCode::Left {
                            // Left at a screen's edge falls back to the rail.
                            if !self.screens.on_key(self.screen, code, self.tick).handled {
                                self.pane = Pane::Sidebar;
                            }
                            return Cmd::none();
                        }
                        let out = self.screens.on_key(self.screen, code, self.tick);
                        if let Some((level, body)) = out.toast {
                            self.notify(level, body);
                        }
                    }
                }
            }
            Msg::MouseDown(pos) => {
                // A press replaces any prior selection and anchors a new one
                // *inside the text container under the pointer* (the screen
                // reports it, mirroring its own layout). The click itself is
                // deferred to release so a drag can preempt it.
                self.clear_selection();
                self.drag_moved = false;
                self.screen_drag = false;
                self.press = Some(self.geom.get().area);
                if self.overlay == Overlay::Drawer {
                    let area = self.geom.get().area;
                    if let Some(drag) = chrome::drawer(self).resize_at(area, pos) {
                        self.drawer_drag = Some((drag.limits(20, area.width), self.drawer_width));
                    }
                }
                if self.overlay == Overlay::None {
                    let content = self.content_rect();
                    if content.contains(pos) {
                        // A drag-aware screen (the board) may claim the
                        // gesture; only if it does not do we start a text
                        // selection — every other screen is unchanged.
                        let grab = self.screens.on_press(self.screen, pos, content);
                        if grab.handled {
                            self.screen_drag = true;
                            if let Some((level, body)) = grab.toast {
                                self.notify(level, body);
                            }
                        } else if let Some(region) =
                            self.screens.selection_region(self.screen, pos, content)
                        {
                            if !region.is_empty() && region.contains(pos) {
                                self.sel_region.set(Some(region));
                                self.selection.start(pos);
                            }
                        }
                    }
                }
            }
            Msg::MouseDrag(pos) => {
                // A terminal only emits Drag on real movement; clamp to the
                // *container* the press began in so the row-major stream can
                // never spill into a neighbouring panel or the chrome.
                if self.screen_drag {
                    let content = self.content_rect();
                    self.screens.on_pointer_drag(self.screen, pos, content);
                    self.drag_moved = true;
                } else if !self.selection.is_empty() {
                    if let Some(r) = self.sel_region.get() {
                        let clamped = Position::new(
                            pos.x.clamp(r.x, r.right().saturating_sub(1)),
                            pos.y.clamp(r.y, r.bottom().saturating_sub(1)),
                        );
                        self.selection.extend(clamped);
                        self.drag_moved = true;
                    }
                }
            }
            Msg::MouseUp(pos) => {
                let had_press = self.press.take().is_some();
                if self.screen_drag {
                    // End of a screen-owned gesture (the board's card drop).
                    let content = self.content_rect();
                    let out = self.screens.on_release(self.screen, pos, content);
                    if let Some((level, body)) = out.toast {
                        self.notify(level, body);
                    }
                    self.screen_drag = false;
                } else if self.drag_moved && !self.selection.is_empty() {
                    // A real drag finished. `view` already extracted the
                    // covered text into `selected`.
                    if self.selected.borrow().trim().is_empty() {
                        self.clear_selection();
                    } else if self.screens.selection_auto_copy(self.screen) {
                        // Auto-copy containers (read-only renders): the
                        // selection *is* a copy — straight to the clipboard.
                        self.do_copy("Copied");
                        self.clear_selection();
                    } else {
                        // Editable containers: keep the selection live so the
                        // user can Ctrl+C to copy or Ctrl+X to cut it.
                        let n = self.selected.borrow().chars().count();
                        self.notify(
                            ToastLevel::Info,
                            format!("Selected {n} chars — Ctrl+C copy · Ctrl+X cut"),
                        );
                    }
                } else if had_press {
                    // No drag → it was a click; selection collapses and the
                    // press is routed exactly as before.
                    self.clear_selection();
                    self.route_click(pos);
                }
                self.drag_moved = false;
            }
            Msg::Scroll { up, at } => {
                // The content shifts under a selection when it scrolls, so
                // drop it (the ADR 0012 §P1 "content changed" clear).
                self.clear_selection();
                if self.overlay == Overlay::None && self.content_rect().contains(at) {
                    self.screens.on_scroll(self.screen, up);
                } else if self.sidebar_rect().contains(at) {
                    self.step_nav(if up { -1 } else { 1 });
                }
            }
        }
        Cmd::none()
    }

    fn view(&self, frame: &mut Frame<'_>) {
        // One sample per painted frame — the header reads it back.
        self.fps.record();
        let area = frame.area();
        // Record exactly what this frame lays out so the click/scroll
        // reducer hit-tests the real geometry, not a guessed size.
        self.geom.set(Self::compute_geom(area));
        // DevTools is opaque and covers the entire screen. Keep notices
        // live, but skip the hidden gallery and its selection.
        if self.overlay == Overlay::DevTools {
            chrome::view_overlays(self, frame, area, false);
            return;
        }
        // Each band owns its full background, including the sidebar
        // and body panels. Painting the whole screen first is redundant.
        let [header, body, footer] = Self::shell_rows(area);
        let [sidebar, content] = Self::body_split(body);

        let cache = self.screen.cache_panel();
        // A stationary screen behind the settings drawer only needs
        // shading once. Keep animated content and text selection live.
        let shaded = self.overlay == Overlay::Drawer
            && cache
            && self.selection.span().is_none()
            && !matches!(
                self.screen,
                Screen::Analytics | Screen::Player | Screen::Chat
            );
        let foreground = |target: &mut Frame<'_>| {
            self.screens.animate(
                self.screen,
                &self.theme,
                self.tick,
                target,
                screens::block_inner(content),
                self.screen_drag && self.press == Some(area),
            );
        };
        let shade = Style::new().fg(self.theme.dim);
        if cache {
            // Board columns have individual revision keys. Shaded panels
            // also contain the selection and any current preview.
            let revision = if !shaded && matches!(self.screen, Screen::Welcome | Screen::Board) {
                0
            } else {
                self.content_revision
            };
            let panel = (
                revision,
                self.screen,
                self.nav,
                self.pane,
                self.theme,
                shaded,
            );
            let draw = |layer: &mut Frame<'_>| {
                chrome::view_content(self, layer, content);
                chrome::view_sidebar(self, layer, sidebar);
                if shaded {
                    foreground(layer);
                    layer.buffer_mut().set_style(body, shade);
                }
            };
            if self.screen == Screen::Board && !shaded {
                let board = &self.screens.board;
                let key = BodyKey {
                    panel,
                    cards: Some(board.card_layout()),
                };
                self.content_cache
                    .render_incremental(key, body, frame, |old, layer| {
                        if let Some(old) = old {
                            if let Some(cards) = old.cards.as_ref().filter(|_| old.panel == panel) {
                                board.draw_cards(
                                    &self.theme,
                                    layer,
                                    screens::block_inner(content),
                                    Some(cards),
                                );
                                return;
                            }
                            layer.buffer_mut().reset();
                        }
                        draw(layer);
                    });
            } else {
                let key = BodyKey { panel, cards: None };
                if shaded {
                    let mut fill = rstui_core::Cell::EMPTY;
                    fill.apply_style(self.theme.body());
                    self.content_cache.render_with_panel(
                        key,
                        body,
                        frame,
                        chrome::drawer(self).panel(area),
                        fill,
                        draw,
                    );
                } else if let Some(slot) =
                    self.day_repair.filter(|_| self.screen == Screen::Calendar)
                {
                    let mut previous = panel;
                    previous.0 = previous.0.wrapping_sub(1);
                    self.content_cache
                        .render_incremental(key, body, frame, |old, layer| {
                            if let Some(old) = old {
                                if old.panel == previous {
                                    self.screens.calendar.repaint_day(
                                        &self.theme,
                                        layer,
                                        screens::block_inner(content),
                                        slot,
                                    );
                                    return;
                                }
                                layer.buffer_mut().reset();
                            }
                            draw(layer);
                        });
                } else {
                    self.content_cache.render_frame(key, body, frame, draw);
                }
            }
        } else {
            chrome::view_sidebar(self, frame, sidebar);
            chrome::view_content(self, frame, content);
        }
        chrome::view_header(self, frame, header);
        if !shaded {
            foreground(frame);
        }
        // Project the selection over the freshly-drawn screen, then draw
        // overlays last so a modal/toast still sits above it.
        if self.press.is_none_or(|at_press| at_press == area) {
            self.project_selection(frame);
        }
        chrome::view_footer(self, frame, footer);
        if shaded {
            frame.buffer_mut().set_style(header, shade);
            frame.buffer_mut().set_style(footer, shade);
        }
        chrome::view_overlays(self, frame, area, shaded);
        // The which-key leader hint, last, bottom-anchored within the body
        // (just above the footer) so an armed prefix is discoverable.
        chrome::view_which_key(self, frame, body);
    }
}

impl KitchenSink {
    /// Pure projection of the caller-owned [`Selection`] (ADR 0012 §P1):
    /// extract the covered text and overlay a high-contrast highlight — both
    /// **confined to the container** the drag began in (`sel_region`), so a
    /// multi-row stream never grabs a neighbouring panel or the chrome.
    /// Reads the selection, never mutates it.
    fn project_selection(&self, frame: &mut Frame<'_>) {
        let mut selected = self.selected.borrow_mut();
        let (Some(panel), Some(span)) = (self.sel_region.get(), self.selection.span()) else {
            selected.clear();
            return;
        };
        let buf = frame.buffer_mut();
        span.copy_into(buf, panel, &mut selected);
        let style = Style::new().fg(self.theme.base).bg(self.theme.accent);
        for (y, columns) in span.rows(panel.intersection(buf.area())) {
            for cell in buf.row_slice_mut(y, columns) {
                cell.apply_style(style);
            }
        }
    }
}

// Accessors the chrome / screens read (kept here so the model fields stay
// private to this module).
impl KitchenSink {
    /// The exact text the current drag-selection covers — what a copy would
    /// yield. Empty when nothing is selected. Exposed for tests and
    /// embedders so the confinement guarantee can be asserted precisely.
    #[must_use]
    pub fn last_selection(&self) -> String {
        self.selected.borrow().clone()
    }

    /// The in-app clipboard (what `Ctrl+V` would paste). Exposed for tests
    /// and embedders.
    #[must_use]
    pub fn clipboard(&self) -> &str {
        &self.clipboard
    }

    pub(crate) fn theme(&self) -> &Theme {
        &self.theme
    }
    /// The keymap registry (chrome reads it to draw live help/footer/drawer).
    pub(crate) fn keymaps(&self) -> &keymap::Keymaps {
        &self.keymaps
    }
    /// The selected action row in the drawer's keymap table.
    pub(crate) fn drawer_sel(&self) -> usize {
        self.drawer_sel
    }
    /// The action currently awaiting a captured key (rebind in progress).
    pub(crate) fn rebind(&self) -> Option<keymap::Action> {
        self.rebind
    }
    /// The active keymap's name (exposed for tests/embedders).
    #[must_use]
    pub fn active_keymap(&self) -> &'static str {
        self.keymaps.active_name()
    }
    pub(crate) fn theme_name(&self) -> &str {
        &self.theme_name
    }
    pub(crate) fn theme_picker(&self) -> &rstui_theme::ThemePickerState {
        &self.theme_picker
    }
    // Rebuild footer key hints after a remap, even within the same map.
    fn edit_keymap(&mut self) -> &mut keymap::Keymaps {
        self.footer.get_mut().take();
        &mut self.keymaps
    }
    pub(crate) fn screen(&self) -> Screen {
        self.screen
    }
    pub(crate) fn nav(&self) -> usize {
        self.nav
    }
    pub(crate) fn pane(&self) -> Pane {
        self.pane
    }
    pub(crate) fn overlay(&self) -> Overlay {
        self.overlay
    }
    pub(crate) fn perf(&self) -> &rstui_devtools::PerfMeter {
        &self.perf
    }
    pub(crate) fn devtools_tab(&self) -> usize {
        self.devtools_tab
    }
    /// A handle to the app's caller-owned perf meter, for installing the
    /// live [`rstui_devtools::DevToolsAdapter`] over
    /// [`rstui_crossterm::run_app_with_observer`]. The returned `Rc`
    /// shares the same meter the live DevTools overlay (`F12`) reads, so
    /// the observer's per-frame writes show up live (ADR 0018).
    #[must_use]
    pub fn perf_meter(&self) -> std::rc::Rc<rstui_devtools::PerfMeter> {
        std::rc::Rc::clone(&self.perf)
    }
    pub(crate) fn tick(&self) -> u64 {
        self.tick
    }
    pub(crate) fn notices(&self) -> &[Notice] {
        &self.notices
    }
    pub(crate) fn palette_query(&self) -> &TextEdit {
        &self.palette_query
    }
    pub(crate) fn palette_row(&self) -> usize {
        self.palette_row
    }
    pub(crate) fn screen_state(&self) -> &ScreenState {
        &self.screens
    }
}

#[cfg(test)]
mod panel_tests {
    use super::*;
    use rstui_core::{Backend, Terminal, TestBackend};

    #[test]
    fn day_drop_uses_the_previous_grid_only_for_one_revision() {
        let (width, height) = (400, 120);
        let mut app = KitchenSink::new(Size::new(width, height));
        app.nav = Screen::Calendar.index();
        app.open_selected();
        let _ = app.screens.calendar.on_key(KeyCode::Char('d'));
        let mut actual = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut reference = Terminal::new(TestBackend::new(width, height)).unwrap();
        let compare = |app: &mut KitchenSink,
                       actual: &mut Terminal<TestBackend>,
                       reference: &mut Terminal<TestBackend>| {
            actual.draw(|f| app.view(f)).unwrap();
            let cache = std::mem::take(&mut app.content_cache);
            reference.draw(|f| app.view(f)).unwrap();
            app.content_cache = cache;
            let body = KitchenSink::shell_rows(Rect::new(0, 0, width, height))[1];
            for y in body.y..body.bottom() {
                assert_eq!(
                    actual.backend().buffer().row_slice(y, 0..width),
                    reference.backend().buffer().row_slice(y, 0..width),
                    "row {y}"
                );
            }
        };
        compare(&mut app, &mut actual, &mut reference);
        let mut start = Position::new(30, 26);
        for (i, at) in [
            Position::new(86, 19),
            Position::new(243, 91),
            Position::new(86, 19),
            Position::new(243, 91),
            Position::new(86, 19),
            Position::new(243, 91),
        ]
        .into_iter()
        .enumerate()
        {
            let _ = app.update(Msg::MouseDown(start));
            assert!(app.screen_drag, "start {i}");
            let _ = app.update(Msg::MouseDrag(at));
            if i < 3 {
                compare(&mut app, &mut actual, &mut reference);
            }
            let _ = app.update(Msg::MouseUp(at));
            assert!(app.day_repair.is_some());
            // Two committed moves sharing one draw must not leave either
            // the first or the intermediate appointment on the screen.
            if i != 3 {
                compare(&mut app, &mut actual, &mut reference);
            }
            start = if i % 2 == 0 {
                Position::new(30, 19)
            } else {
                Position::new(214, 90)
            };
        }
        let _ = app.update(Msg::MouseDown(start));
        let _ = app.update(Msg::MouseUp(start));
        assert!(app.day_repair.is_none());
        compare(&mut app, &mut actual, &mut reference);
    }

    #[test]
    fn moving_cards_in_batches_matches_a_fresh_board() {
        for (width, height) in [(71, 18), (140, 48), (400, 120)] {
            let mut app = KitchenSink::new(Size::new(width, height));
            app.nav = Screen::Board.index();
            app.open_selected();
            let mut actual = Terminal::new(TestBackend::new(width, height)).unwrap();
            let mut reference = Terminal::new(TestBackend::new(width, height)).unwrap();
            for i in 0..40 {
                let batch: &[KeyCode] = match i % 6 {
                    // Crossing and returning changes row order without
                    // changing the count of either column.
                    1 => &[KeyCode::Right, KeyCode::Up, KeyCode::Left],
                    2 => &[KeyCode::Right, KeyCode::Right, KeyCode::Right],
                    3 => &[KeyCode::Left, KeyCode::Left],
                    4 => &[KeyCode::Down, KeyCode::Left],
                    5 => &[KeyCode::Up, KeyCode::Up],
                    _ => &[],
                };
                for &key in batch {
                    let _ = app.screens.board.on_key(key);
                }
                app.overlay = if i % 17 == 15 {
                    Overlay::Drawer
                } else {
                    Overlay::None
                };
                actual.draw(|f| app.view(f)).unwrap();
                let saved = std::mem::take(&mut app.content_cache);
                reference.draw(|f| app.view(f)).unwrap();
                app.content_cache = saved;
                // The live frame counter is allowed to change in the header.
                let body = KitchenSink::shell_rows(Rect::new(0, 0, width, height))[1];
                for y in body.y..body.bottom() {
                    assert_eq!(
                        actual.backend().buffer().row_slice(y, 0..width),
                        reference.backend().buffer().row_slice(y, 0..width),
                        "width {width}, update {i}, row {y}"
                    );
                }
            }
        }
    }

    #[test]
    fn drawer_matches_a_fresh_backdrop_as_it_uncovers_each_panel() {
        rstui_widgets::RenderCache::new().scope(|| {
            let mut app = KitchenSink::new(Size::new(140, 48));
            let mut actual = Terminal::new(TestBackend::new(140, 48)).unwrap();
            for screen in Screen::ALL.iter().copied().filter(|s| s.cache_panel()) {
                app.overlay = Overlay::None;
                app.nav = screen.index();
                app.open_selected();
                actual.draw(|f| app.view(f)).unwrap();
                app.overlay = Overlay::Drawer;
                for width in [36, 98, 140, 60, 20] {
                    app.drawer_width = width;
                    let _ = app.update(Msg::Tick);
                    actual.draw(|f| app.view(f)).unwrap();

                    // Independent paint, using the ordinary drawer to
                    // shade the completed page and both live strips.
                    let mut plain = Terminal::new(TestBackend::new(140, 48)).unwrap();
                    plain
                        .draw(|frame| {
                            let area = frame.area();
                            let [header, body, footer] = KitchenSink::shell_rows(area);
                            let [sidebar, content] = KitchenSink::body_split(body);
                            chrome::view_content(&app, frame, content);
                            chrome::view_sidebar(&app, frame, sidebar);
                            chrome::view_header(&app, frame, header);
                            app.screens.animate(
                                screen,
                                &app.theme,
                                app.tick,
                                frame,
                                screens::block_inner(content),
                                app.screen_drag && app.press == Some(area),
                            );
                            app.project_selection(frame);
                            chrome::view_footer(&app, frame, footer);
                            chrome::view_overlays(&app, frame, area, false);
                            chrome::view_which_key(&app, frame, body);
                        })
                        .unwrap();
                    let a = actual.backend();
                    let b = plain.backend();
                    for (i, (left, right)) in a
                        .buffer()
                        .cells()
                        .iter()
                        .zip(b.buffer().cells())
                        .enumerate()
                    {
                        assert_eq!(
                            left,
                            right,
                            "{screen:?} width {width} at ({}, {})",
                            i % 140,
                            i / 140
                        );
                    }
                    assert_eq!(a.cursor_visible(), b.cursor_visible());
                }
                app.overlay = Overlay::None;
                compare_with_repaint(&app, &mut actual);
            }
        });
    }

    #[test]
    fn drawer_resize_uses_painted_edges_and_cancels_on_interruptions() {
        let mut app = KitchenSink::new(Size::new(80, 24));
        app.overlay = Overlay::Drawer;
        let mut terminal = Terminal::new(TestBackend::new(400, 120)).unwrap();
        terminal.draw(|f| app.view(f)).unwrap();
        let edge = Position::new(364, 75);
        let target = Position::new(304, 45);
        for interrupt in [
            Msg::CancelPointer,
            Msg::Key(KeyCode::Esc, KeyModifiers::NONE),
            Msg::Resized(Size::new(250, 100)),
        ] {
            let _ = app.update(Msg::MouseDown(edge));
            let _ = app.update(Msg::MouseDrag(target));
            assert_eq!(app.drawer_width, 96);
            compare_with_repaint(&app, &mut terminal);
            let _ = app.update(interrupt);
            let _ = app.update(Msg::MouseUp(target));
            assert_eq!(app.drawer_width, 36);
            assert!(app.drawer_drag.is_none() && app.press.is_none());
            assert_eq!(app.overlay, Overlay::Drawer);
            compare_with_repaint(&app, &mut terminal);
        }
        let _ = app.update(Msg::MouseDown(edge));
        let _ = app.update(Msg::MouseUp(target));
        assert_eq!(app.drawer_width, 96);
        let _ = app.update(Msg::MouseDown(target));
        let _ = app.update(Msg::MouseUp(Position::new(399, 60)));
        assert_eq!(app.drawer_width, 20);
        compare_with_repaint(&app, &mut terminal);
    }

    fn compare_with_repaint(app: &KitchenSink, terminal: &mut Terminal<TestBackend>) {
        terminal.draw(|f| app.view(f)).unwrap();
        let size = terminal.backend().buffer().area();
        // Start from a blank terminal to check both the cache key and the
        // diff against the previous frame. Only the FPS header uses wall time.
        app.content_cache.clear();
        let mut fresh = Terminal::new(TestBackend::new(size.width, size.height)).unwrap();
        fresh.draw(|f| app.view(f)).unwrap();
        let left = terminal.backend();
        let right = fresh.backend();
        let width = usize::from(size.width);
        for (i, (a, b)) in left
            .buffer()
            .cells()
            .iter()
            .zip(right.buffer().cells())
            .enumerate()
            .skip(width)
        {
            assert_eq!(a, b, "{:?} at ({}, {})", app.screen, i % width, i / width);
        }
        assert_eq!(left.cursor_visible(), right.cursor_visible());
        if left.cursor_visible() {
            assert_eq!(
                terminal.backend_mut().cursor_position(),
                fresh.backend_mut().cursor_position()
            );
        }
    }

    #[test]
    fn tab_stays_inside_the_calendar_editor_until_dismissed() {
        let mut app = KitchenSink::new(Size::new(140, 48));
        app.nav = Screen::Calendar.index();
        app.open_selected();
        for code in [KeyCode::Char('n'), KeyCode::Tab] {
            let _ = app.update(Msg::Key(code, KeyModifiers::NONE));
        }
        assert!(app.screens.calendar.editing());
        assert_eq!(app.pane, Pane::Content);
        for code in [KeyCode::Esc, KeyCode::Tab] {
            let _ = app.update(Msg::Key(code, KeyModifiers::NONE));
        }
        assert!(!app.screens.calendar.editing());
        assert_eq!(app.pane, Pane::Sidebar);
    }

    #[test]
    fn replay_matches_new_paint_across_ticks_navigation_focus_and_theme() {
        rstui_widgets::RenderCache::new().scope(|| {
            let mut app = KitchenSink::new(Size::new(140, 48));
            let mut terminal = Terminal::new(TestBackend::new(140, 48)).unwrap();
            for screen in Screen::ALL {
                app.nav = screen.index();
                app.open_selected();
                compare_with_repaint(&app, &mut terminal);
                for msg in [
                    Msg::Tick,
                    Msg::Key(KeyCode::Down, KeyModifiers::NONE),
                    Msg::Tick,
                ] {
                    let _ = app.update(msg);
                    compare_with_repaint(&app, &mut terminal);
                }
                app.pane = Pane::Sidebar;
                compare_with_repaint(&app, &mut terminal);
                app.set_theme(Theme::new(app.theme.mode.toggled()));
                compare_with_repaint(&app, &mut terminal);
            }
        });
    }
}
