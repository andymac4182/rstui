//! One-line pager and page-size selector for local and remote data.

use crate::PageState;
use rstui_core::{Buffer, InlineText, Modifier, Position, Rect, Style, Widget};
use std::num::NonZeroUsize;

/// Intent shared by pointer and keyboard input. A successful change can
/// trigger a request in the reducer. The server owns any opaque cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageAction {
    /// Go to the first page of a known collection.
    First,
    /// Request the preceding window.
    Previous,
    /// Request the next window.
    Next,
    /// Go to the last page of a known collection.
    Last,
    /// Change page size while preserving the first visible record.
    Size(NonZeroUsize),
}

impl PageState {
    /// Apply a UI action and report whether the page or size changed.
    pub fn apply(&mut self, action: PageAction) -> bool {
        match action {
            PageAction::First => self.go_to(0),
            PageAction::Last => self.go_to(usize::MAX),
            PageAction::Previous => self.previous(),
            PageAction::Next => self.advance(),
            PageAction::Size(size) => {
                if size.get() == self.size() {
                    return false;
                }
                self.resize(size);
                true
            }
        }
    }
}

/// A page label, active navigation targets and an optional size selector.
/// Unknown totals omit first and last, and use the server's continuation
/// flag. Use [`PageState::apply`] in the reducer, followed by a request if
/// data is remote.
#[derive(Debug, Clone, Copy)]
pub struct PageControls<'a> {
    page: PageState,
    sizes: &'a [usize],
    focus: Option<PageAction>,
    normal: Style,
    active: Style,
    disabled: Style,
}
impl<'a> PageControls<'a> {
    /// Show the navigation actions and page count.
    #[must_use]
    pub fn new(page: PageState) -> Self {
        Self {
            page,
            sizes: &[],
            focus: None,
            normal: Style::new(),
            active: Style::new().add_modifier(Modifier::REVERSED),
            disabled: Style::new().add_modifier(Modifier::DIM),
        }
    }
    /// Offer these page sizes, in order. Zero sizes are skipped.
    #[must_use]
    pub fn sizes(mut self, sizes: &'a [usize]) -> Self {
        self.sizes = sizes;
        self
    }
    /// Highlight a keyboard target.
    #[must_use]
    pub fn focus(mut self, focus: Option<PageAction>) -> Self {
        self.focus = focus;
        self
    }
    /// Base, focused and inactive styles.
    #[must_use]
    pub fn styles(mut self, normal: Style, active: Style, disabled: Style) -> Self {
        self.normal = normal;
        self.active = active;
        self.disabled = disabled;
        self
    }
    /// Return only visible, enabled actions. Separators and the
    /// current page size have no action.
    #[must_use]
    pub fn hit_test(self, area: Rect, pos: Position) -> Option<PageAction> {
        if !area.contains(pos) || pos.y != area.y {
            return None;
        }
        let mut hit = None;
        self.layout(area, |rect, _, _, action| {
            if rect.contains(pos) {
                hit = action;
            }
        });
        hit
    }
    fn layout(self, area: Rect, mut paint: impl FnMut(Rect, &str, Style, Option<PageAction>)) {
        if area.is_empty() {
            return;
        }
        let mut x = area.x;
        let mut draw = |label: &str, target: Option<PageAction>, enabled: bool| {
            let width = (area.right().saturating_sub(x)).min(label.chars().count() as u16);
            if width == 0 {
                return false;
            }
            let style = if !enabled {
                self.normal.patch(self.disabled)
            } else if target.is_some() && target == self.focus {
                self.normal.patch(self.active)
            } else {
                self.normal
            };
            paint(
                Rect::new(x, area.y, width, 1),
                label,
                style,
                target.filter(|_| enabled),
            );
            x = x.saturating_add(width).saturating_add(1);
            x < area.right()
        };
        let first = self.page.has_previous();
        let next = self.page.has_next();
        let pages = self.page.pages();
        if pages.is_some() {
            draw("«", Some(PageAction::First), first);
        }
        draw("‹", Some(PageAction::Previous), first);
        let page = self.page.index().saturating_add(1);
        let text = match pages {
            Some(total) => {
                InlineText::<64>::new(format_args!("Page {}/{}", page.min(total), total))
            }
            None => InlineText::new(format_args!("Page {page}")),
        };
        draw(text.as_str(), None, true);
        draw("›", Some(PageAction::Next), next);
        if pages.is_some() {
            draw("»", Some(PageAction::Last), next);
        }
        if !self.sizes.is_empty() {
            draw("  Rows", None, true);
            for &n in self.sizes {
                let Some(size) = NonZeroUsize::new(n) else {
                    continue;
                };
                let current = n == self.page.size();
                let label = if current {
                    InlineText::<24>::new(format_args!("[{n}]"))
                } else {
                    InlineText::new(format_args!("{n}"))
                };
                if !draw(label.as_str(), Some(PageAction::Size(size)), !current) {
                    break;
                }
            }
        }
    }
}
impl Widget for PageControls<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        self.layout(area, |rect, label, style, _| {
            let clip = rect.intersection(buf.area());
            if clip.is_empty() {
                return;
            }
            let cells = buf.row_slice_mut(clip.y, clip.x..clip.right());
            for (cell, ch) in cells
                .iter_mut()
                .zip(label.chars().skip(usize::from(clip.x - rect.x)))
            {
                cell.symbol = ch;
                cell.apply_style(style);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labels_have_only_enabled_targets_and_resize_preserves_anchor() {
        let mut page = PageState::new(NonZeroUsize::new(25).unwrap(), Some(77));
        let area = Rect::new(3, 3, 60, 2);
        let clicks = |page: PageState| {
            let view = PageControls::new(page).sizes(&[0, 10, 25, 50]);
            let mut buf = Buffer::empty(area);
            view.render(area, &mut buf);
            let mut actions = Vec::new();
            for x in area.x..area.right() {
                assert!(view.hit_test(area, Position::new(x, 4)).is_none());
                if let Some(a) = view.hit_test(area, Position::new(x, 3)) {
                    assert_ne!(buf.get(Position::new(x, 3)).unwrap().symbol, ' ');
                    if actions.last() != Some(&a) {
                        actions.push(a);
                    }
                }
            }
            actions
        };
        let ten = PageAction::Size(NonZeroUsize::new(10).unwrap());
        let fifty = PageAction::Size(NonZeroUsize::new(50).unwrap());
        assert_eq!(
            clicks(page),
            [PageAction::Next, PageAction::Last, ten, fifty]
        );
        assert!(page.apply(PageAction::Last));
        assert_eq!(
            clicks(page),
            [PageAction::First, PageAction::Previous, ten, fifty]
        );
        assert!(page.apply(ten));
        assert_eq!(page.offset(), 70);
        assert!(!page.apply(ten));
        assert!(page.apply(PageAction::First));
        page.received(Some(0), false);
        assert!(!page.apply(PageAction::Next));
        assert_eq!(clicks(page).len(), 2);
        let mut server = PageState::new(NonZeroUsize::new(25).unwrap(), None);
        assert_eq!(clicks(server), [ten, fifty]);
        server.received(None, true);
        assert_eq!(clicks(server), [PageAction::Next, ten, fifty]);
        assert!(server.apply(PageAction::Next));
        assert_eq!(clicks(server), [PageAction::Previous, ten, fifty]);
        assert!(!server.apply(PageAction::Last));
    }
}
