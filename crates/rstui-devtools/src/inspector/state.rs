use super::{
    Inspector, InspectorHit, InspectorLayout, InspectorPanel, InspectorSelection,
    InspectorSettings, SourceLocation,
};
use rstui_core::{
    Constraint, Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind, Rect,
};

/// Navigation is applied locally. The application handles external
/// actions after releasing any borrowed snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum InspectorAction {
    /// No matching target. The surrounding application may use the event.
    Ignored,
    /// Inspector navigation, selection or size changed.
    Changed,
    /// Hide the workspace.
    Close,
    /// Toggle recording. Apply this to the log and meter as appropriate.
    TogglePause,
    /// Clear the active history, subject to the application's policy.
    Clear(usize),
    /// Begin editing a filter for this panel.
    Filter(usize),
    /// Cycle the minimum log severity for this panel.
    Level(usize),
    /// Perform the application's default action for a row.
    Activate(InspectorSelection),
    /// Application may reveal the file or copy a location.
    Source(SourceLocation),
}

/// Caller-owned navigation. The state retains only numbers, never a
/// reference into the current panel collection.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct InspectorState {
    pub(super) settings: InspectorSettings,
    pub(super) selected: Option<u64>,
    pub(super) first: usize,
    pub(super) detail: usize,
    pub(super) detail_focus: bool,
    dragging: bool,
}

impl InspectorState {
    /// Restore preferences. A missing tab is clamped on the next input.
    #[must_use]
    pub fn new(settings: InspectorSettings) -> Self {
        let settings = InspectorSettings {
            split: settings.split.clamp(10, 90),
            ..settings
        };
        Self {
            settings,
            ..Self::default()
        }
    }
    /// Current serializable settings.
    #[must_use]
    pub fn settings(&self) -> InspectorSettings {
        self.settings
    }
    /// Activate a panel by index and return to its initial selection.
    pub fn select_panel(&mut self, tab: usize) {
        self.settings.tab = tab;
        self.follow();
    }
    /// Release pinned selection and follow the panel's preferred end.
    pub fn follow(&mut self) {
        self.selected = None;
        self.first = 0;
        self.detail = 0;
        self.detail_focus = false;
        self.dragging = false;
    }
    /// Pin a key in the active panel even if it is temporarily hidden.
    pub fn select(&mut self, key: u64) {
        self.selected = Some(key);
        self.detail = 0;
        self.detail_focus = false;
    }

    /// Apply a key or pointer event using the same area used for drawing.
    /// Tab and arrows switch panels. Up, Down, Home, End and Page keys
    /// traverse rows. Use `d` to scroll fields, `s` to change orientation,
    /// `v` to hide fields and a divider drag or `+`/`-` to resize.
    pub fn handle(
        &mut self,
        panels: &[&dyn InspectorPanel],
        area: Rect,
        event: &Event,
    ) -> InspectorAction {
        use InspectorAction::*;
        if let Some(key) = event.as_key_press() {
            if key.code == KeyCode::Esc {
                return Close;
            }
        }
        let Some(tab) = Inspector::new(panels, self).tab() else {
            return Ignored;
        };
        if tab != self.settings.tab {
            self.select_panel(tab);
        }
        let snapshot = Inspector::new(panels, self);
        let regions = snapshot.regions(area);
        let details = regions.details;
        let panel = panels[tab];
        let key = match event {
            Event::Mouse(ev) => {
                use MouseEventKind::*;
                let hit = snapshot.hit_test(area, ev.position);
                match ev.kind {
                    Down(MouseButton::Left) => {
                        self.dragging = hit == Some(InspectorHit::Divider);
                        match hit {
                            Some(InspectorHit::Tab(i)) => self.select_panel(i),
                            Some(InspectorHit::Row(item)) => {
                                let first = Inspector::new(panels, self).visible(area).start;
                                self.select(item.key);
                                self.first = first;
                            }
                            Some(InspectorHit::Details) => self.detail_focus = true,
                            Some(InspectorHit::Source(loc)) => return Source(loc),
                            Some(InspectorHit::Divider) => {}
                            None => return Ignored,
                        }
                        return Changed;
                    }
                    Drag(MouseButton::Left) if self.dragging => {
                        if let Some(pane) = regions.split {
                            let basis = if regions.columns {
                                regions.body.width
                            } else {
                                regions.body.height
                            };
                            if let Constraint::Length(n) = pane.resize_to(regions.body, ev.position)
                            {
                                let span = u32::from(basis - 1);
                                self.settings.split =
                                    ((u32::from(n) * 100 + span / 2) / span).clamp(10, 90) as u16;
                            }
                        }
                        return Changed;
                    }
                    Up(MouseButton::Left) if self.dragging => {
                        self.dragging = false;
                        return Changed;
                    }
                    ScrollLeft if area.contains(ev.position) => KeyCode::Left,
                    ScrollRight if area.contains(ev.position) => KeyCode::Right,
                    ScrollUp | ScrollDown if area.contains(ev.position) => {
                        self.detail_focus = details.contains(ev.position);
                        if regions.tabs.contains(ev.position) {
                            if ev.kind == ScrollUp {
                                KeyCode::Left
                            } else {
                                KeyCode::Right
                            }
                        } else if ev.kind == ScrollUp {
                            KeyCode::Up
                        } else {
                            KeyCode::Down
                        }
                    }
                    _ => return Ignored,
                }
            }
            Event::Key(k)
                if k.kind == KeyEventKind::Repeat
                    && matches!(
                        k.code,
                        KeyCode::Enter
                            | KeyCode::Char(' ' | 'c' | 'o' | 'd' | 's' | 'v' | 'a' | '/' | 'l')
                    ) =>
            {
                return Ignored;
            }
            Event::Key(k)
                if k.kind != KeyEventKind::Release
                    && k.code == KeyCode::Tab
                    && k.modifiers == KeyModifiers::SHIFT =>
            {
                KeyCode::BackTab
            }
            Event::Key(k)
                if k.kind != KeyEventKind::Release
                    && (k.modifiers == KeyModifiers::NONE
                        || k.modifiers == KeyModifiers::SHIFT
                            && matches!(k.code, KeyCode::BackTab | KeyCode::Char('+'))) =>
            {
                k.code
            }
            Event::Resize(_) | Event::FocusLost => {
                self.dragging = false;
                return Changed;
            }
            _ => return Ignored,
        };
        if details.is_empty() {
            self.detail_focus = false;
        }
        let snapshot = Inspector::new(panels, self);
        match key {
            KeyCode::Left | KeyCode::BackTab => {
                self.select_panel(tab.checked_sub(1).unwrap_or(panels.len() - 1))
            }
            KeyCode::Right | KeyCode::Tab => self.select_panel((tab + 1) % panels.len()),
            KeyCode::Char('d') if !details.is_empty() => self.detail_focus = !self.detail_focus,
            KeyCode::Char('v') => {
                self.settings.details = !self.settings.details;
                self.detail_focus = false;
            }
            KeyCode::Char('s') => {
                self.settings.layout = match self.settings.layout {
                    InspectorLayout::Auto if regions.columns => InspectorLayout::Stacked,
                    InspectorLayout::Auto => InspectorLayout::Columns,
                    InspectorLayout::Columns => InspectorLayout::Stacked,
                    InspectorLayout::Stacked => InspectorLayout::Columns,
                };
            }
            KeyCode::Char('a') => self.settings.layout = InspectorLayout::Auto,
            KeyCode::Char('+') => self.settings.split = (self.settings.split + 5).min(90),
            KeyCode::Char('-') => self.settings.split = (self.settings.split - 5).max(10),
            KeyCode::Char(' ') => return TogglePause,
            KeyCode::Char('c') => return Clear(tab),
            KeyCode::Char('/') => return Filter(tab),
            KeyCode::Char('l') => return Level(tab),
            KeyCode::Enter => return snapshot.selection().map_or(Ignored, Activate),
            KeyCode::Char('o') => return snapshot.source().map_or(Ignored, Source),
            KeyCode::Home
            | KeyCode::End
            | KeyCode::Up
            | KeyCode::Down
            | KeyCode::PageDown
            | KeyCode::PageUp => {
                let step = |position: usize, last: usize, page: u16| match key {
                    KeyCode::Home => 0,
                    KeyCode::End => last,
                    KeyCode::Up => position.saturating_sub(1),
                    KeyCode::Down => position.saturating_add(1).min(last),
                    KeyCode::PageUp => position.saturating_sub(usize::from(page.max(1))),
                    _ => position.saturating_add(usize::from(page.max(1))).min(last),
                };
                if self.detail_focus {
                    let last = snapshot.field_limit(details);
                    self.detail = step(self.detail.min(last), last, snapshot.field_height(details));
                } else if key == KeyCode::End && panel.follow_tail() {
                    self.follow();
                } else if let Some(last) = panel.len().checked_sub(1) {
                    let visible = snapshot.visible(area);
                    let from = snapshot.selection().map_or(visible.start, |s| s.row);
                    let index = step(from, last, regions.rows.height);
                    self.first = visible.start;
                    self.select(panel.key(index));
                    self.first = Inspector::new(panels, self).visible(area).start;
                }
            }
            _ => return Ignored,
        }
        Changed
    }
}
