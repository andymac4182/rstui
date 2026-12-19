//! One horizontal control strip for predicates, grouping and sort priority.

use super::{Columns, FilterStyle, Predicate, SortKey, label};
use crate::SortDirection;
use rstui_core::{Buffer, InlineText, Position, Rect, Style, Widget};

/// Mutable rule order for a table. Changes do not move the source data.
/// Reproject in the reducer after updating these controls.
#[derive(Debug, Clone, Default)]
pub struct TableControls {
    groups: Vec<u64>,
    sorts: Vec<SortKey>,
}

impl TableControls {
    /// Keys in hierarchy order for [`TableGroups::project`](super::TableGroups::project).
    #[must_use]
    pub fn groups(&self) -> &[u64] {
        &self.groups
    }
    /// Ordered sort priorities for [`TableQuery::sort`](super::TableQuery::sort).
    #[must_use]
    pub fn sorts(&self) -> &[SortKey] {
        &self.sorts
    }
    /// Append a grouping key or remove it if already present.
    pub fn toggle_group(&mut self, column: u64) -> bool {
        if let Some(i) = self.groups.iter().position(|&id| id == column) {
            self.groups.remove(i);
            false
        } else {
            self.groups.push(column);
            true
        }
    }
    /// Cycle unsorted, ascending, descending, unsorted. Preserve the priority
    /// and missing-value policy of other rules when `additive` is true.
    pub fn toggle_sort(&mut self, column: u64, additive: bool) {
        let previous = self.sorts.iter().find(|s| s.column == column).copied();
        if !additive {
            self.sorts.clear();
        }
        match previous {
            None => self
                .sorts
                .push(SortKey::new(column, SortDirection::Ascending)),
            Some(mut key) if key.direction == SortDirection::Ascending => {
                key.direction = SortDirection::Descending;
                self.set_sort(key);
            }
            Some(_) => self.sorts.retain(|s| s.column != column),
        }
    }
    /// Add or replace one rule without changing its priority.
    pub fn set_sort(&mut self, key: SortKey) {
        if let Some(old) = self.sorts.iter_mut().find(|s| s.column == key.column) {
            *old = key;
        } else {
            self.sorts.push(key);
        }
    }
    /// Remove the sorting rule at a priority index.
    pub fn remove_sort(&mut self, index: usize) -> Option<SortKey> {
        (index < self.sorts.len()).then(|| self.sorts.remove(index))
    }
    /// Remove the grouping key at a depth.
    pub fn remove_group(&mut self, index: usize) -> Option<u64> {
        (index < self.groups.len()).then(|| self.groups.remove(index))
    }
    /// Move a grouping key by a signed distance. Returns its new focus index.
    pub fn move_group(&mut self, index: usize, by: isize) -> Option<usize> {
        shift(&mut self.groups, index, by)
    }
    /// Move a sort priority by a signed distance. Returns its new focus index.
    pub fn move_sort(&mut self, index: usize, by: isize) -> Option<usize> {
        shift(&mut self.sorts, index, by)
    }
    /// Clear both lists without releasing capacity.
    pub fn clear(&mut self) {
        self.groups.clear();
        self.sorts.clear();
    }
}

fn shift<T>(keys: &mut [T], index: usize, by: isize) -> Option<usize> {
    if index >= keys.len() {
        return None;
    }
    let target = index.saturating_add_signed(by).min(keys.len() - 1);
    if target < index {
        keys[target..=index].rotate_right(1);
    }
    if target > index {
        keys[index..=target].rotate_left(1);
    }
    Some(target)
}

/// Interaction with an item at its original list index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterHit {
    /// Focus, edit or reorder this item.
    Field(usize),
    /// The trailing close mark.
    Remove(usize),
}

#[derive(Clone, Copy)]
enum Rules<'a> {
    Choices(&'a crate::ComboState<'a>),
    Filter(&'a [(u64, Predicate<'a>)]),
    Group(&'a [u64]),
    Sort(&'a [SortKey]),
}

/// Active predicates, grouping levels or prioritized sorts. Label and
/// close targets are calculated during the same layout pass as drawing.
#[derive(Clone, Copy)]
pub struct FilterBar<'a> {
    columns: Option<&'a Columns>,
    rules: Rules<'a>,
    offset: usize,
    focus: Option<usize>,
    style: FilterStyle,
}

struct Strip<'a> {
    area: Rect,
    buf: Option<&'a mut Buffer>,
    style: Style,
    x: u16,
}
impl Strip<'_> {
    fn text(&mut self, s: &str) {
        let width = (self.area.right() - self.x).saturating_sub(2);
        if width == 0 {
            return;
        }
        let len = s.chars().take(usize::from(width)).count() as u16;
        if let Some(buf) = &mut self.buf {
            let area = Rect::new(self.x, self.area.y, len, 1).intersection(buf.area());
            if !area.is_empty() {
                label(buf, area, s, usize::from(area.x - self.x), self.style);
            }
        }
        self.x += len;
    }
    fn rule(&mut self, rule: Predicate<'_>) {
        match rule {
            Predicate::Contains(text) => {
                self.text(" contains ");
                self.text(text);
            }
            Predicate::Fuzzy(text) => {
                self.text(" ≈ ");
                self.text(text);
            }
            Predicate::Missing(yes) => self.text(if yes { " is empty" } else { " is present" }),
            Predicate::Facet(selection) => self.text(
                InlineText::<40>::new(format_args!(" ({} selected)", selection.len())).as_str(),
            ),
            Predicate::Equal(v) => {
                self.text(" = ");
                v.with_text(|s| self.text(s));
            }
            Predicate::Between(lo, hi) => {
                self.text(" ");
                lo.with_text(|s| self.text(s));
                self.text("–");
                hi.with_text(|s| self.text(s));
            }
        }
    }
}
impl<'a> FilterBar<'a> {
    /// Render a removable list of predicates.
    #[must_use]
    pub fn new(columns: &'a Columns, filters: &'a [(u64, Predicate<'a>)]) -> Self {
        Self {
            columns: Some(columns),
            rules: Rules::Filter(filters),
            offset: 0,
            focus: None,
            style: FilterStyle::default(),
        }
    }
    /// Removable tags in selection order. Resolve hits through
    /// [`ComboState::selected_ids`](crate::ComboState::selected_ids).
    #[must_use]
    pub fn choices(state: &'a crate::ComboState<'a>) -> Self {
        Self {
            columns: None,
            rules: Rules::Choices(state),
            offset: 0,
            focus: None,
            style: FilterStyle::default(),
        }
    }
    /// Render the ordered list of grouping keys.
    #[must_use]
    pub fn grouping(columns: &'a Columns, groups: &'a [u64]) -> Self {
        Self {
            rules: Rules::Group(groups),
            ..Self::new(columns, &[])
        }
    }
    /// Render the sort direction and priority of each active sort.
    #[must_use]
    pub fn sorting(columns: &'a Columns, sorts: &'a [SortKey]) -> Self {
        Self {
            rules: Rules::Sort(sorts),
            ..Self::new(columns, &[])
        }
    }
    /// Set the starting chip and absolute focus index.
    #[must_use]
    pub fn window(mut self, offset: usize, focus: Option<usize>) -> Self {
        self.offset = offset;
        self.focus = focus;
        self
    }
    /// Set label, focus and close mark styles.
    #[must_use]
    pub fn style(mut self, style: FilterStyle) -> Self {
        self.style = style;
        self
    }
    /// Resolve a field or a close action. Empty space and separator gaps miss.
    #[must_use]
    pub fn hit_test(&self, area: Rect, position: Position) -> Option<FilterHit> {
        if !area.contains(position) || position.y != area.y {
            return None;
        }
        self.layout(area, None, Some(position.x))
    }
    fn layout(
        &self,
        area: Rect,
        buf: Option<&mut Buffer>,
        pointer: Option<u16>,
    ) -> Option<FilterHit> {
        if area.is_empty() {
            return None;
        }
        let len = match self.rules {
            Rules::Choices(v) => v.selected_ids().len(),
            Rules::Filter(v) => v.len(),
            Rules::Group(v) => v.len(),
            Rules::Sort(v) => v.len(),
        };
        let mut part = Strip {
            area,
            buf,
            x: area.x,
            style: self.style.normal,
        };
        for index in self.offset..len {
            if part.x >= area.right() {
                break;
            }
            let start = part.x;
            let key = match self.rules {
                Rules::Choices(v) => v.selected_ids()[index],
                Rules::Filter(v) => v[index].0,
                Rules::Group(v) => v[index],
                Rules::Sort(v) => v[index].column,
            };
            let focused = self.focus == Some(index);
            part.style = if focused {
                self.style.normal.patch(self.style.focused)
            } else {
                self.style.normal
            };
            if matches!(self.rules, Rules::Group(_) | Rules::Sort(_)) {
                part.text(InlineText::<24>::new(format_args!("{}. ", index + 1)).as_str());
            }
            let text = match self.rules {
                Rules::Choices(v) => v.label(key),
                _ => self.columns.and_then(|cols| {
                    cols.position(key)
                        .and_then(|i| cols.at(i))
                        .or_else(|| cols.all().iter().find(|c| c.id == key))
                        .map(|c| c.label.as_str())
                }),
            };
            if let Some(text) = text.filter(|s| !s.is_empty()) {
                part.text(text);
            } else {
                part.text(InlineText::<24>::new(format_args!("#{key}")).as_str());
            }
            match self.rules {
                Rules::Filter(v) => part.rule(v[index].1),
                Rules::Choices(_) | Rules::Group(_) => {}
                Rules::Sort(v) => part.text(if v[index].direction == SortDirection::Ascending {
                    " ↑"
                } else {
                    " ↓"
                }),
            }
            if part.x == start {
                if let Some(buf) = &mut part.buf {
                    buf.set_cell(Position::new(start, area.y), '…', part.style);
                }
                return (pointer == Some(start)).then_some(FilterHit::Field(index));
            }
            let close = part.x + 1;
            if let Some(buf) = &mut part.buf {
                buf.set_cell(Position::new(part.x, area.y), ' ', part.style);
                buf.set_cell(
                    Position::new(close, area.y),
                    '×',
                    part.style.patch(self.style.accent),
                );
            }
            if pointer == Some(close) {
                return Some(FilterHit::Remove(index));
            }
            if pointer.is_some_and(|x| (start..close).contains(&x)) {
                return Some(FilterHit::Field(index));
            }
            part.x = close.saturating_add(2);
        }
        None
    }
}
impl Widget for FilterBar<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        self.layout(area, Some(buf), None);
    }
}
