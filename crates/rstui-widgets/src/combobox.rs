//! Searchable choices with stable keys and separate highlight and selection.
//!
//! ```
//! use rstui_widgets::{Choice, ComboState, Combobox};
//! use rstui_core::{Buffer, KeyCode, Rect, Widget};
//! let mut state = ComboState::new([Choice::new(1,"Build"), Choice::new(2,"Deploy")]);
//! state.search("dep");
//! state.key(KeyCode::Enter, 6);
//! assert!(state.selected().contains(&2));
//! let mut buf = Buffer::empty(Rect::new(0,0,30,6));
//! Combobox::new(&state).render(buf.area(), &mut buf);
//! ```

use crate::request_id::RequestId;
use crate::{CheckState, Input, Paragraph};
use rstui_core::{
    Alignment, Buffer, Color, KeyCode, Modifier, Position, Rect, Style, TextEdit, Widget,
};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

/// A stable choice shared by single- and multiple-selection pickers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice<'a> {
    /// Stable across filtering, sorting and remote pages.
    pub id: u64,
    /// Main label.
    pub label: Cow<'a, str>,
    /// Secondary text, also included in local searches.
    pub detail: Cow<'a, str>,
    /// Disabled options remain visible but cannot be chosen.
    pub disabled: bool,
}
impl<'a> Choice<'a> {
    /// New enabled choice.
    #[must_use]
    pub fn new(id: u64, label: impl Into<Cow<'a, str>>) -> Self {
        Self {
            id,
            label: label.into(),
            detail: Cow::Borrowed(""),
            disabled: false,
        }
    }
    /// Add secondary text.
    #[must_use]
    pub fn detail(mut self, text: impl Into<Cow<'a, str>>) -> Self {
        self.detail = text.into();
        self
    }
    /// Mark as unavailable.
    #[must_use]
    pub fn disabled(mut self, yes: bool) -> Self {
        self.disabled = yes;
        self
    }
}

/// Reducer results. A query change is an opportunity to debounce a remote load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComboAction {
    /// Key had no active action.
    Ignored,
    /// Search text changed.
    Search,
    /// Only cursor or highlight changed.
    Moved,
    /// The chosen key and its new checked state.
    Selected(u64, bool),
    /// The user asked to close the picker.
    Dismiss,
}

/// A ticket identifying a single option request. A later search, replacement
/// or request invalidates it, even if the search text returns to its old value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChoiceRequest(RequestId);

/// Caller-owned options and query projection. Input edits update the filtered
/// index. The view borrows only intersecting options. Remote mode leaves
/// ordering and filtering to the server.
#[derive(Debug)]
pub struct ComboState<'a> {
    options: Vec<Choice<'a>>,
    positions: HashMap<u64, usize>,
    order: Vec<u64>,
    retained: HashMap<u64, Cow<'a, str>>,
    pending: Option<ChoiceRequest>,
    query: TextEdit,
    matches: Vec<usize>,
    highlight: Option<usize>,
    offset: usize,
    selected: HashSet<u64>,
    multiple: bool,
    remote: bool,
    loading: bool,
    error: Option<String>,
}
impl<'a> ComboState<'a> {
    /// Start in single-selection mode. Duplicate keys keep the first entry.
    #[must_use]
    pub fn new(options: impl IntoIterator<Item = Choice<'a>>) -> Self {
        let mut state = Self {
            options: Vec::new(),
            positions: HashMap::new(),
            order: Vec::new(),
            retained: HashMap::new(),
            pending: None,
            query: TextEdit::new(),
            matches: Vec::new(),
            highlight: None,
            offset: 0,
            selected: HashSet::new(),
            multiple: false,
            remote: false,
            loading: false,
            error: None,
        };
        state.replace(options);
        state
    }
    /// Enable multi-select. Returning to single mode keeps the lowest selected ID.
    #[must_use]
    pub fn multiple(mut self, yes: bool) -> Self {
        self.multiple = yes;
        if !yes && self.selected.len() > 1 {
            let first = self.selected.iter().min().copied();
            self.selected.retain(|id| Some(*id) == first);
            self.order.retain(|id| Some(*id) == first);
            self.retained.retain(|&id, _| Some(id) == first);
        }
        self
    }
    /// Keep the provider's result order and skip local filtering.
    #[must_use]
    pub fn remote(mut self, yes: bool) -> Self {
        self.remote = yes;
        self.refilter(None);
        self
    }
    /// Replace the current result set, preserving selected keys even across
    /// pages. A pending or error message is cleared by successful results.
    pub fn replace(&mut self, options: impl IntoIterator<Item = Choice<'a>>) {
        let highlighted = self.highlighted().map(|o| o.id);
        // Move selected labels into the off-page cache without cloning.
        for option in self.options.drain(..) {
            if self.selected.contains(&option.id) {
                self.retained.insert(option.id, option.label);
            }
        }
        self.positions.clear();
        for option in options {
            if let std::collections::hash_map::Entry::Vacant(entry) =
                self.positions.entry(option.id)
            {
                entry.insert(self.options.len());
                self.retained.remove(&option.id);
                self.options.push(option);
            }
        }
        self.pending = None;
        self.loading = false;
        self.error = None;
        self.refilter(highlighted);
    }
    /// Begin a remote search. Return this ticket with the worker response.
    pub fn request(&mut self) -> ChoiceRequest {
        self.loading();
        let ticket = ChoiceRequest(RequestId::next());
        self.pending = Some(ticket);
        ticket
    }
    /// Accept results once, only for the latest outstanding request.
    pub fn receive(
        &mut self,
        ticket: ChoiceRequest,
        options: impl IntoIterator<Item = Choice<'a>>,
    ) -> bool {
        if self.pending != Some(ticket) {
            return false;
        }
        self.replace(options);
        true
    }
    /// Report a failure only if the request is still current.
    pub fn reject(&mut self, ticket: ChoiceRequest, error: impl Into<String>) -> bool {
        if self.pending != Some(ticket) {
            return false;
        }
        self.fail(error);
        true
    }
    /// Invalidate an outstanding request and hide the loading indicator.
    pub fn cancel(&mut self) {
        self.pending = None;
        self.loading = false;
    }
    /// Show loading feedback. Existing results stay readable.
    pub fn loading(&mut self) {
        self.pending = None;
        self.loading = true;
        self.error = None
    }
    /// Retain available choices and mark a failed load.
    pub fn fail(&mut self, error: impl Into<String>) {
        self.loading = false;
        self.pending = None;
        self.error = Some(error.into())
    }
    /// Current search text.
    #[must_use]
    pub fn query(&self) -> &str {
        self.query.value()
    }
    /// Set the filter. ASCII comparisons ignore case.
    pub fn search(&mut self, text: impl Into<String>) {
        self.cancel();
        self.error = None;
        self.query.set_value(text);
        self.refilter(None)
    }
    /// Count of filtered choices.
    #[must_use]
    pub fn len(&self) -> usize {
        if self.filtered() {
            self.matches.len()
        } else {
            self.options.len()
        }
    }
    /// Whether the current query has no results.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn filtered(&self) -> bool {
        !self.remote && !self.query.is_empty()
    }
    /// Borrow an option by filtered position.
    #[must_use]
    pub fn option(&self, index: usize) -> Option<&Choice<'a>> {
        self.options.get(if self.filtered() {
            *self.matches.get(index)?
        } else {
            index
        })
    }
    fn refilter(&mut self, retain: Option<u64>) {
        self.matches.clear();
        if self.filtered() {
            let needle = self.query.value().as_bytes();
            let contains = |v: &str| {
                v.as_bytes()
                    .windows(needle.len())
                    .any(|s| s.eq_ignore_ascii_case(needle))
            };
            self.matches.extend(
                self.options
                    .iter()
                    .enumerate()
                    .filter_map(|(i, o)| (contains(&o.label) || contains(&o.detail)).then_some(i)),
            );
        }
        self.highlight = retain
            .and_then(|id| {
                (0..self.len()).find(|&i| self.option(i).is_some_and(|o| !o.disabled && o.id == id))
            })
            .or_else(|| (0..self.len()).find(|&i| self.enabled(i)));
        self.offset = 0;
    }
    /// Active keyboard choice before confirmation.
    #[must_use]
    pub fn highlighted(&self) -> Option<&Choice<'a>> {
        self.option(self.highlight?)
    }
    /// All committed keys, independent of search text and page.
    #[must_use]
    pub fn selected(&self) -> &HashSet<u64> {
        &self.selected
    }
    /// Stable selection order for keyboard navigation and tags.
    #[must_use]
    pub fn selected_ids(&self) -> &[u64] {
        &self.order
    }
    /// Label for a loaded choice or a selected choice on a previous page.
    #[must_use]
    pub fn label(&self, id: u64) -> Option<&str> {
        self.positions
            .get(&id)
            .map(|&i| self.options[i].label.as_ref())
            .or_else(|| self.retained.get(&id).map(|v| v.as_ref()))
    }
    fn select_id(&mut self, id: u64) {
        if self.selected.insert(id) {
            self.order.push(id);
        }
    }
    /// Restore a selection, including choices not in the current remote page.
    pub fn set_selected(&mut self, ids: impl IntoIterator<Item = u64>) {
        self.selected.clear();
        self.order.clear();
        for id in ids {
            self.select_id(id);
            if !self.multiple {
                break;
            }
        }
        self.retained.retain(|id, _| self.selected.contains(id));
    }
    /// Remove a selected chip or tag.
    pub fn remove(&mut self, id: u64) -> bool {
        if !self.selected.remove(&id) {
            return false;
        }
        self.order.retain(|&key| key != id);
        self.retained.remove(&id);
        true
    }
    /// Remove all committed values. The search and highlight are retained.
    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.order.clear();
        self.retained.clear();
    }
    /// Aggregate the check state of enabled, matching choices.
    #[must_use]
    pub fn checked(&self) -> CheckState {
        let mut total = 0;
        let mut yes = 0;
        for i in 0..self.len() {
            if let Some(o) = self.option(i).filter(|o| !o.disabled) {
                total += 1;
                yes += usize::from(self.selected.contains(&o.id));
            }
        }
        CheckState::group(yes, total)
    }
    /// Set the checked state of all enabled matches in multi-select mode.
    pub fn select_visible(&mut self, checked: bool) {
        if !self.multiple {
            return;
        }
        for i in 0..self.len() {
            if let Some(id) = self.option(i).filter(|o| !o.disabled).map(|o| o.id) {
                if checked {
                    self.select_id(id);
                } else {
                    self.selected.remove(&id);
                }
            }
        }
        if !checked {
            self.order.retain(|id| self.selected.contains(id));
        }
    }
    fn enabled(&self, i: usize) -> bool {
        self.option(i).is_some_and(|o| !o.disabled)
    }
    fn height(&self, height: usize) -> usize {
        height.saturating_sub(1 + usize::from(self.error.is_some() || self.loading))
    }
    fn first(&self, height: usize) -> usize {
        let h = self.height(height);
        let mut top = self.offset.min(self.len().saturating_sub(h));
        if let Some(i) = self.highlight {
            top = top.min(i).max((i + 1).saturating_sub(h.max(1)));
        }
        top
    }
    /// Highlight and commit an enabled option at the given filtered position.
    pub fn choose(&mut self, index: usize) -> ComboAction {
        let Some(o) = self.option(index).filter(|o| !o.disabled) else {
            return ComboAction::Ignored;
        };
        let id = o.id;
        self.highlight = Some(index);
        let selected = if self.multiple {
            if self.remove(id) {
                false
            } else {
                self.select_id(id);
                true
            }
        } else {
            self.clear_selection();
            self.select_id(id);
            true
        };
        ComboAction::Selected(id, selected)
    }
    /// Edit the search or navigate the choices. Pass the full picker height.
    /// Enter commits in either mode. Escape leaves closing to the parent.
    pub fn key(&mut self, key: KeyCode, height: usize) -> ComboAction {
        use KeyCode::*;
        match key {
            Enter => {
                return self
                    .highlight
                    .map_or(ComboAction::Ignored, |i| self.choose(i));
            }
            Esc => return ComboAction::Dismiss,
            Up | Down | PageUp | PageDown | Home | End => {
                let step = if matches!(key, PageUp | PageDown) {
                    self.height(height).max(1)
                } else {
                    1
                };
                let current = self.highlight.unwrap_or(0);
                let target = match key {
                    Home => (0..self.len()).find(|&i| self.enabled(i)),
                    End => (0..self.len()).rev().find(|&i| self.enabled(i)),
                    Up | PageUp => {
                        let target = current.saturating_sub(step);
                        (0..=target)
                            .rev()
                            .find(|&i| self.enabled(i))
                            .or_else(|| (target..current).find(|&i| self.enabled(i)))
                    }
                    _ => {
                        let target = current
                            .saturating_add(step)
                            .min(self.len().saturating_sub(1));
                        (target..self.len())
                            .find(|&i| self.enabled(i))
                            .or_else(|| (current + 1..target).rev().find(|&i| self.enabled(i)))
                    }
                };
                if let Some(i) = target {
                    self.highlight = Some(i)
                }
                self.offset = self.first(height);
                return ComboAction::Moved;
            }
            Char(c) if !c.is_control() => self.query.insert_char(c),
            Backspace if self.query.delete_backward() => {}
            Delete if self.query.delete_forward() => {}
            Left => {
                self.query.move_left();
                return ComboAction::Moved;
            }
            Right => {
                self.query.move_right();
                return ComboAction::Moved;
            }
            _ => return ComboAction::Ignored,
        }
        self.cancel();
        self.error = None;
        self.refilter(None);
        ComboAction::Search
    }
}

/// Search field followed by a clipped option list. Single and multiple
/// modes share the same geometry and input state.
#[derive(Debug, Clone, Copy)]
pub struct Combobox<'a> {
    state: &'a ComboState<'a>,
    placeholder: &'a str,
    empty: &'a str,
    highlight: Style,
    focused: bool,
}
impl<'a> Combobox<'a> {
    /// Borrow a prepared index. No filtering occurs in the view.
    #[must_use]
    pub fn new(state: &'a ComboState<'a>) -> Self {
        Self {
            state,
            placeholder: "Search",
            empty: "No matches",
            highlight: Style::new().add_modifier(Modifier::REVERSED),
            focused: true,
        }
    }
    /// Search prompt.
    #[must_use]
    pub fn placeholder(mut self, text: &'a str) -> Self {
        self.placeholder = text;
        self
    }
    /// Empty-state text.
    #[must_use]
    pub fn empty(mut self, text: &'a str) -> Self {
        self.empty = text;
        self
    }
    /// Style of the highlighted option.
    #[must_use]
    pub fn highlight_style(mut self, style: Style) -> Self {
        self.highlight = style;
        self
    }
    /// Show or suppress the cursor.
    #[must_use]
    pub fn focused(mut self, yes: bool) -> Self {
        self.focused = yes;
        self
    }
    /// Filtered choice index at a pointer position. The prompt, status,
    /// disabled options and unused space return none.
    #[must_use]
    pub fn hit(&self, area: Rect, pos: Position) -> Option<usize> {
        if !area.contains(pos) || pos.y == area.y {
            return None;
        }
        let height = usize::from(area.bottom() - area.y);
        let row = usize::from(pos.y - area.y - 1);
        if row >= self.state.height(height) {
            return None;
        }
        let i = self.state.first(height).checked_add(row)?;
        self.state.enabled(i).then_some(i)
    }
}

impl Widget for Combobox<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let state = self.state;
        let height = usize::from(area.bottom() - area.y);
        let row = |y| Rect::new(area.x, y, area.width, 1);
        Input::new(&state.query)
            .placeholder(self.placeholder)
            .focused(self.focused)
            .render(row(area.y), buf);
        if height < 2 {
            return;
        }
        let top = state.first(height);
        let count = state.height(height);
        for (n, i) in (top..state.len()).take(count).enumerate() {
            let Some(o) = state.option(i) else { continue };
            let marker = match (state.multiple, state.selected.contains(&o.id)) {
                (true, true) => "[x] ",
                (true, false) => "[ ] ",
                (false, true) => "● ",
                (false, false) => "  ",
            };
            let rect = row(area.y + 1 + n as u16);
            let base = if o.disabled {
                Style::new().add_modifier(Modifier::DIM)
            } else {
                Style::new()
            };
            let hint = base.add_modifier(Modifier::DIM);
            Paragraph::render_runs(
                [
                    (marker, base),
                    (o.label.as_ref(), base),
                    ("  ", base),
                    (o.detail.as_ref(), hint),
                ]
                .into_iter(),
                Alignment::Left,
                None,
                rect,
                buf,
            );
            if state.highlight == Some(i) {
                buf.set_style(rect, self.highlight)
            }
        }
        let (text, style) = if let Some(err) = state.error.as_deref() {
            (err, Style::new().fg(Color::Red))
        } else if state.loading {
            ("Loading…", Style::new().add_modifier(Modifier::DIM))
        } else if state.is_empty() {
            (self.empty, Style::new())
        } else {
            return;
        };
        let y = if state.is_empty() {
            area.y + 1
        } else {
            area.bottom() - 1
        };
        Paragraph::render_runs(
            std::iter::once((text, style)),
            Alignment::Left,
            None,
            row(y),
            buf,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_multi_selection_search_and_keyboard_skip_disabled() {
        let mut s = ComboState::new(
            (0..10_000).map(|i| Choice::new(i, format!("Room-{i:04}")).disabled(i == 901)),
        )
        .multiple(true);
        s.search("room-090");
        assert_eq!(s.len(), 10);
        assert_eq!(s.key(KeyCode::Enter, 4), ComboAction::Selected(900, true));
        s.key(KeyCode::Down, 4);
        assert_eq!(s.highlighted().unwrap().id, 902);
        assert_eq!(s.checked(), CheckState::Mixed);
        s.select_visible(true);
        assert_eq!(s.selected().len(), 9);
        assert_eq!(s.checked(), CheckState::Checked);
        s.key(KeyCode::End, 4);
        let area = Rect::new(2, 4, 36, 4);
        assert_eq!(Combobox::new(&s).hit(area, Position::new(4, 7)), Some(9));
        s.loading();
        assert_eq!(Combobox::new(&s).hit(area, Position::new(4, 7)), None);
        s.replace([
            Choice::new(909, "Room-0909"),
            Choice::new(901, "Room-0901").disabled(true),
        ]);
        assert_eq!(s.highlighted().unwrap().id, 909);
        assert_eq!(s.selected().len(), 9);
        assert_eq!(s.choose(1), ComboAction::Ignored);
        s.search("unavailable");
        assert!(s.is_empty());
        assert_eq!(s.key(KeyCode::Enter, 1), ComboAction::Ignored);
    }

    #[test]
    fn remote_pages_keep_choices_and_server_order_with_feedback() {
        let mut s = ComboState::new([]).remote(true);
        s.search("backend query");
        s.replace([
            Choice::new(7, "A"),
            Choice::new(7, "duplicate"),
            Choice::new(5, "B"),
        ]);
        assert_eq!(s.len(), 2);
        s.choose(1);
        s.replace([Choice::new(4, "C")]);
        s.fail("offline");
        let area = Rect::new(2, 1, 21, 3);
        let mut buf = Buffer::empty(area);
        Combobox::new(&s).render(area, &mut buf);
        assert_eq!(buf.get(Position::new(2, 3)).unwrap().symbol, 'o');
        assert!(s.selected().contains(&5));
        s.choose(0);
        assert_eq!(s.selected(), &HashSet::from([4]));
    }
}

#[cfg(test)]
mod requests {
    use super::*;
    use crate::{FilterBar, FilterHit};
    #[test]
    fn stale_results_cannot_replace_newer_choices_or_lose_selected_labels() {
        let mut state = ComboState::new([
            Choice::new(1, "one".to_owned()),
            Choice::new(2, "two"),
            Choice::new(2, "ignored"),
        ])
        .multiple(true)
        .remote(true);
        state.set_selected([2, 1, 2, 99]);
        assert_eq!(state.selected_ids(), [2, 1, 99]);
        assert_eq!(state.label(2), Some("two"));
        let old = state.request();
        state.key(KeyCode::Char('t'), 6);
        assert!(!state.receive(old, [Choice::new(3, "stale")]));
        let later = state.request();
        let fresh = state.request();
        assert!(!state.reject(later, "late"));
        assert!(state.receive(fresh, [Choice::new(2, "two*"), Choice::new(3, "three")]));
        assert!(!state.receive(fresh, []));
        assert_eq!(state.label(1), Some("one"));
        assert_eq!(state.label(2), Some("two*"));
        let area = Rect::new(0, 0, 40, 1);
        let strip = FilterBar::choices(&state);
        let mut buf = Buffer::empty(area);
        strip.render(area, &mut buf);
        assert_eq!(
            strip.hit_test(area, Position::new(5, 0)),
            Some(FilterHit::Remove(0))
        );
        assert_eq!(buf.get(Position::new(7, 0)).unwrap().symbol, 'o');
        state.select_visible(false);
        assert_eq!(state.selected_ids(), [1, 99]);
        assert!(state.remove(1));
        assert!(state.label(1).is_none());
        let job = state.request();
        state.cancel();
        assert!(!state.reject(job, "late"));
        let mut state = state.multiple(false);
        state.choose(1);
        assert_eq!(state.selected_ids(), [3]);
        state.clear_selection();
        assert!(state.selected_ids().is_empty());
    }
}
