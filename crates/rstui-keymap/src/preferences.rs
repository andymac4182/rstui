//! Searchable preferences for the current profile and active dispatch scopes.

use crate::{Action, BindingConflict, Chord, HeldKeys, Keymaps, Recording, ShortcutRecorder};
use rstui_core::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, Position, Rect};
use std::{collections::HashMap, fmt::Write, ops::Range};

mod view;
pub use view::ShortcutStyle;

/// Result of handling input in [`ShortcutPreferences`]. Only
/// [`Self::Saved`] and [`Self::Profile`] change persistent settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreferenceChange {
    /// No key command matched.
    Ignored,
    /// Move, search, or edit the pending shortcut.
    Changed,
    /// An existing binding would be shadowed. The draft stays open.
    Conflict(BindingConflict),
    /// The draft reached [`crate::MAX_CHORDS`].
    Full,
    /// Save the active overrides, including [`Keymaps::scoped_overrides`].
    Saved(Action),
    /// Changed the active keymap.
    Profile(&'static str),
    /// Esc while browsing with no active search.
    Close,
}

#[derive(Debug)]
struct Row {
    action: Action,
    scope: Option<&'static str>,
    name: &'static str,
    first: usize,
    label: Range<usize>,
    keys: Range<usize>,
    modified: bool,
    active: bool,
    formatted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Browse,
    Search,
    Record,
    Append,
}

/// A shortcut configuration screen with virtual rows, search, editing,
/// alternative chords, profile selection and context-aware conflict checks.
/// Keep this model in your app, pass it the same [`Keymaps`] for each
/// edit and call [`Self::refresh`] after external changes. Render by reference.
///
/// ```
/// use rstui_core::{KeyCode,KeyEvent,Rect};
/// use rstui_keymap::{Action,Keymaps,PreferenceChange,ShortcutPreferences};
/// let mut maps=Keymaps::new();
/// let mut editor=ShortcutPreferences::new(&maps);
/// editor.set_filter("app.help");
/// let area=Rect::new(0,0,80,24);
/// for key in [KeyCode::Enter,KeyCode::F(6),KeyCode::Enter] {
///     editor.handle(KeyEvent::from_code(key), &mut maps, area);
/// }
/// assert_eq!(maps.override_for(None,Action::Help),Some("f6"));
/// ```
#[derive(Debug)]
pub struct ShortcutPreferences {
    revision: Option<rstui_core::RequestId>,
    rows: Vec<Row>,
    // Slot and tail registration per action within a context.
    groups: HashMap<(Option<&'static str>, Action), (usize, usize)>,
    next: Vec<usize>,
    labels: String,
    visible: Vec<usize>,
    selected: usize,
    profile: &'static str,
    query: String,
    modified_only: bool,
    mode: Mode,
    draft: ShortcutRecorder,
    quote: bool,
    held: HeldKeys,
    describe: fn(Action) -> &'static str,
    style: ShortcutStyle,
}

impl ShortcutPreferences {
    /// Collect the bindings eligible in the current context.
    #[must_use]
    pub fn new(maps: &Keymaps) -> Self {
        let mut panel = Self {
            revision: None,
            rows: Vec::new(),
            groups: HashMap::new(),
            next: Vec::new(),
            labels: String::new(),
            visible: Vec::new(),
            selected: 0,
            profile: "",
            query: String::with_capacity(128),
            modified_only: false,
            mode: Mode::Browse,
            draft: ShortcutRecorder::new(Action::Help),
            quote: false,
            held: HeldKeys::default(),
            describe: Action::help,
            style: ShortcutStyle::default(),
        };
        panel.refresh(maps);
        panel
    }

    /// Use application-specific descriptions alongside the action IDs.
    #[must_use]
    pub fn descriptions(mut self, describe: fn(Action) -> &'static str) -> Self {
        self.describe = describe;
        for row in &mut self.rows {
            if row.active {
                row.name = describe(row.action)
            }
        }
        self.filter();
        self
    }
    /// Set row, caption and selection styles.
    #[must_use]
    pub fn style(mut self, style: ShortcutStyle) -> Self {
        self.style = style;
        self
    }
    /// Enable held-key hints on a terminal that reports key releases.
    /// Pass all input to [`Self::handle_event`], including focus changes.
    #[must_use]
    pub fn track_releases(mut self, limit: usize) -> Self {
        self.held = HeldKeys::with_releases(limit);
        self
    }
    /// Pressed-key state used for hints.
    #[must_use]
    pub fn held(&self) -> &HeldKeys {
        &self.held
    }
    fn group(&mut self, maps: &Keymaps, map: &crate::Keymap) {
        self.rows.clear();
        self.labels.clear();
        self.groups.clear();
        // Each scope and action has one row, even if registered more than
        // once. Link all its registrations in dispatch order. A link past
        // the end of the map marks the end of that row.
        self.next.clear();
        self.next.resize(map.binds.len(), map.binds.len());
        // Scoped registrations precede globals, including after later
        // focus changes. Only visible groups pay for label formatting.
        let bindings = map.binds.iter().enumerate();
        for (pos, binding) in bindings
            .clone()
            .filter(|(_, b)| b.context.is_some())
            .chain(bindings.filter(|(_, b)| b.context.is_none()))
        {
            let action = binding.action;
            let scope = binding.context;
            let (_, tail) = self.groups.entry((scope, action)).or_insert_with(|| {
                let idx = self.rows.len();
                self.rows.push(Row {
                    action,
                    scope,
                    name: "",
                    active: false,
                    formatted: false,
                    first: pos,
                    label: 0..0,
                    keys: 0..0,
                    modified: false,
                });
                (idx, pos)
            });
            if *tail != pos {
                self.next[*tail] = pos;
                *tail = pos;
            }
        }
        for id in maps
            .overrides()
            .map(|(a, _)| (None, a))
            .chain(maps.scoped_overrides().map(|(s, a, _)| (Some(s), a)))
        {
            if let Some(&(row, _)) = self.groups.get(&id) {
                self.rows[row].modified = true;
            }
        }
        // One string holds all labels, including generated jump targets.
        // Leave space for the stock profiles so cycling them never grows it.
        self.labels.reserve(self.rows.len().min(24) * 24);
    }
    /// Refresh after profile, scope or binding changes. Switching focus can
    /// reuse labels from the same profile. A group is formatted the first
    /// time its context becomes active. Preserve selection by action and
    /// scope where possible. Cancel drafts for actions no longer visible.
    pub fn refresh(&mut self, maps: &Keymaps) {
        let previous = self.selected();
        self.profile = maps.active_name();
        let profile = maps.prepared();
        let map = &profile.map;
        if self.revision != Some(profile.revision) {
            self.group(maps, map);
            self.revision = Some(profile.revision);
        }
        let scope = maps.scope();
        for row in &mut self.rows {
            row.active = scope.allows(row.scope);
            if !row.active {
                continue;
            }
            row.name = (self.describe)(row.action);
            if row.formatted {
                continue;
            }
            let start = self.labels.len();
            self.labels.push_str(row.action.id());
            if let Action::Goto(n) = row.action {
                write!(self.labels, ".{n}").expect("writing to String");
            }
            row.label = start..self.labels.len();
            let keys = self.labels.len();
            let mut pos = row.first;
            while let Some(binding) = map.binds.get(pos) {
                for sequence in binding.triggers.as_slice() {
                    if self.labels.len() != keys {
                        self.labels.push_str(" / ");
                    }
                    sequence.append_display(map.leader, &mut self.labels);
                }
                pos = self.next[pos];
            }
            row.keys = keys..self.labels.len();
            row.formatted = true;
        }

        self.visible
            .reserve(self.rows.len().saturating_sub(self.visible.len()));
        self.filter();
        if let Some(pair) = previous {
            if let Some(i) = self.visible.iter().position(|&j| {
                let row = &self.rows[j];
                (row.scope, row.action) == pair
            }) {
                self.selected = i;
                if self.editing() {
                    self.draft.refresh(maps)
                }
            } else {
                self.cancel_edit()
            }
        }
    }
    /// Number of matching action and scope pairs.
    #[must_use]
    pub fn len(&self) -> usize {
        self.visible.len()
    }
    /// Whether the current filter has no matches.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.visible.is_empty()
    }
    /// Named context and action of the selected row. A global action has no context.
    #[must_use]
    pub fn selected(&self) -> Option<(Option<&'static str>, Action)> {
        let row = self.rows.get(*self.visible.get(self.selected)?)?;
        Some((row.scope, row.action))
    }
    /// Select a row by its filtered index.
    pub fn select(&mut self, index: usize) -> bool {
        if self.editing() || index >= self.len() {
            return false;
        }
        self.selected = index;
        true
    }
    /// Active search. The UI accepts up to 128 bytes of UTF-8.
    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }
    /// Search by action ID, description, scope, or displayed bindings.
    /// ASCII case is ignored. Changing the filter cancels a recording.
    pub fn set_filter(&mut self, query: &str) {
        self.cancel_edit();
        self.query.clear();
        for c in query.chars().filter(|c| !c.is_control()) {
            if self.query.len() + c.len_utf8() > 128 {
                break;
            }
            self.query.push(c);
        }
        self.filter()
    }
    fn filter(&mut self) {
        let query = self.query.trim().as_bytes();
        let matches = |text: &str| {
            query.is_empty()
                || text
                    .as_bytes()
                    .windows(query.len())
                    .any(|w| w.eq_ignore_ascii_case(query))
        };
        self.visible.clear();
        for (i, row) in self.rows.iter().enumerate() {
            if row.active
                && (!self.modified_only || row.modified)
                && (matches(&self.labels[row.label.clone()])
                    || matches(row.name)
                    || matches(row.scope.unwrap_or("global"))
                    || matches(&self.labels[row.keys.clone()]))
            {
                self.visible.push(i);
            }
        }
        self.selected = 0;
    }
    /// The open recording, including any pending conflict.
    #[must_use]
    pub fn recording(&self) -> Option<&ShortcutRecorder> {
        self.editing().then_some(&self.draft)
    }
    fn editing(&self) -> bool {
        matches!(self.mode, Mode::Record | Mode::Append)
    }
    fn cancel_edit(&mut self) {
        if self.editing() {
            self.draft.clear();
            self.mode = Mode::Browse;
        }
        self.quote = false;
    }
    /// Start a replacement or add an alternative to the selected command.
    pub fn record(&mut self, append: bool) -> bool {
        let Some((scope, action)) = self.selected() else {
            return false;
        };
        self.draft.begin(action, scope, append);
        self.mode = if append { Mode::Append } else { Mode::Record };
        self.quote = false;
        true
    }
    /// Map a pointer to a filtered row. Pass the result to [`Self::select`].
    #[must_use]
    pub fn hit_test(&self, area: Rect, point: Position) -> Option<usize> {
        let rows = self.body(area);
        if !rows.contains(point) {
            return None;
        }
        let index = self.start(rows.height) + usize::from(point.y - rows.y);
        (index < self.len()).then_some(index)
    }

    /// Process keys, focus changes and held hints. Unhandled events may
    /// still change the held-key display, reported as [`PreferenceChange::Changed`].
    pub fn handle_event(
        &mut self,
        event: &Event,
        now_ms: u64,
        maps: &mut Keymaps,
        area: Rect,
    ) -> PreferenceChange {
        let changed = self.held.update(event, now_ms);
        if matches!(event, Event::FocusGained | Event::FocusLost) {
            maps.cancel_sequence();
            self.quote = false;
        }
        let result = event
            .as_key_press()
            .map_or(PreferenceChange::Ignored, |key| {
                self.handle(key, maps, area)
            });
        if changed && result == PreferenceChange::Ignored {
            PreferenceChange::Changed
        } else {
            result
        }
    }
    /// Browse with arrows, Page Up/Down, Home and End. Slash searches,
    /// Tab filters to modified rows, F2 cycles profiles. Enter replaces,
    /// Space adds an alternative, Backspace restores defaults, Delete
    /// proposes disabling a binding. In a recording, Ctrl+V quotes the
    /// next key so that even an unmodified Enter or Esc can be bound.
    pub fn handle(&mut self, key: KeyEvent, maps: &mut Keymaps, area: Rect) -> PreferenceChange {
        use PreferenceChange::{Changed, Ignored};
        if !key.is_press() {
            return Ignored;
        }
        if self.editing() {
            return self.edit(key, maps);
        }
        if self.mode == Mode::Search {
            match key.code {
                KeyCode::Esc => {
                    self.mode = Mode::Browse;
                    self.set_filter("")
                }
                KeyCode::Enter => self.mode = Mode::Browse,
                KeyCode::Backspace => {
                    self.query.pop();
                    self.filter();
                }
                KeyCode::Char(c)
                    if !c.is_control()
                        && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT)
                        && self.query.len() + c.len_utf8() <= 128 =>
                {
                    self.query.push(c);
                    self.filter()
                }
                _ => return Ignored,
            }
            return Changed;
        }
        if !key.modifiers.is_empty() {
            return Ignored;
        }
        let page = usize::from(self.body(area).height).max(1);
        let last = self.len().saturating_sub(1);
        match key.code {
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => self.selected = (self.selected + 1).min(last),
            KeyCode::Home => self.selected = 0,
            KeyCode::End => self.selected = last,
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(page),
            KeyCode::PageDown => self.selected = self.selected.saturating_add(page).min(last),
            _ if key.kind == KeyEventKind::Repeat => return Ignored,
            KeyCode::Esc if self.modified_only || !self.query.is_empty() => {
                self.modified_only = false;
                self.set_filter("")
            }
            KeyCode::Esc => return PreferenceChange::Close,
            KeyCode::Char('/') => self.mode = Mode::Search,
            KeyCode::Tab => {
                self.modified_only = !self.modified_only;
                self.filter()
            }
            KeyCode::F(2) => {
                let profile = maps.cycle();
                self.refresh(maps);
                return PreferenceChange::Profile(profile);
            }
            KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Delete => {
                if !self.record(key.code == KeyCode::Char(' ')) {
                    return Ignored;
                }
                maps.cancel_sequence();
                if key.code == KeyCode::Delete {
                    self.draft.clear()
                }
            }
            KeyCode::Backspace => {
                let Some((scope, action)) = self.selected() else {
                    return Ignored;
                };
                if !maps.reset_override(scope, action) {
                    return Ignored;
                }
                self.refresh(maps);
                return PreferenceChange::Saved(action);
            }
            _ => return Ignored,
        }
        Changed
    }

    fn edit(&mut self, key: KeyEvent, maps: &mut Keymaps) -> PreferenceChange {
        use PreferenceChange::{Changed, Ignored};
        if key.kind != KeyEventKind::Press {
            return Ignored;
        }
        let result = if self.quote {
            self.quote = false;
            self.draft.record(Chord::from_event(&key), maps)
        } else if key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char('v') {
            self.quote = true;
            return Changed;
        } else {
            self.draft.handle(key, maps)
        };
        match result {
            Recording::Ignored => Ignored,
            Recording::Changed => Changed,
            Recording::Cancelled => {
                self.cancel_edit();
                Changed
            }
            Recording::Conflict(c) => PreferenceChange::Conflict(c),
            Recording::Full => PreferenceChange::Full,
            Recording::Saved => {
                let Some((_, action)) = self.selected() else {
                    return Ignored;
                };
                self.cancel_edit();
                self.refresh(maps);
                PreferenceChange::Saved(action)
            }
        }
    }
}

#[cfg(test)]
mod tests;
