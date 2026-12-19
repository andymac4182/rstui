//! Nest a screen under a path and a compact section switch.
//!
//! The reducer owns labels, navigation history, focus and selection. Use
//! [`RouteOutlet::content_area`] to pass body clicks to a nested screen.
//! [`crate::ResourceView`] can occupy the body during a load or retry.

use crate::{Breadcrumb, Tabs};
use rstui_core::{Buffer, KeyEvent, Line, Modifier, Position, Rect, Style, Widget};

/// An original label index, including when earlier labels are hidden.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum RouteHit {
    /// A visible breadcrumb.
    Crumb(usize),
    /// A section in the segmented tab strip.
    Section(usize),
}

/// A path, an optional section switch and a body that can itself contain
/// another outlet. Empty label slices take no space. With insufficient
/// height, chrome is clipped from the bottom like the rest of the view.
#[derive(Debug, Clone)]
pub struct RouteOutlet<'a, W> {
    path: &'a [Line<'a>],
    sections: &'a [Line<'a>],
    active: usize,
    body: W,
    bar: Style,
    emphasis: Style,
    selection: Style,
}
impl<'a, W> RouteOutlet<'a, W> {
    /// Use a retained path above a child widget.
    #[must_use]
    pub fn new(path: &'a [Line<'a>], body: W) -> Self {
        Self {
            path,
            sections: &[],
            active: 0,
            body,
            bar: Style::new(),
            emphasis: Style::new().add_modifier(Modifier::BOLD),
            selection: Style::new().add_modifier(Modifier::REVERSED),
        }
    }
    /// Show a row of sections with `active` selected.
    #[must_use]
    pub fn sections(mut self, labels: &'a [Line<'a>], active: usize) -> Self {
        self.sections = labels;
        self.active = active;
        self
    }
    /// Style the header rows, last path label and selected tab.
    #[must_use]
    pub fn styles(mut self, bar: Style, emphasis: Style, selection: Style) -> Self {
        self.bar = bar;
        self.emphasis = emphasis;
        self.selection = selection;
        self
    }
    fn rows(&self, area: Rect) -> [Rect; 3] {
        let path = area.height.min(u16::from(!self.path.is_empty()));
        let tabs = (area.height - path).min(u16::from(!self.sections.is_empty()));
        let top = area.y.saturating_add(path);
        [
            Rect::new(area.x, area.y, area.width, path),
            Rect::new(area.x, top, area.width, tabs),
            Rect::new(
                area.x,
                top.saturating_add(tabs),
                area.width,
                area.height - path - tabs,
            ),
        ]
    }
    fn path(&self) -> Breadcrumb<'a> {
        Breadcrumb::new(self.path)
            .style(self.bar)
            .emphasis_style(self.emphasis)
    }
    fn tabs(&self) -> Tabs<'a> {
        Tabs::segmented(self.sections, self.active)
            .style(self.bar)
            .highlight_style(self.selection)
    }
    /// Exact rectangle given to the nested widget.
    #[must_use]
    pub fn content_area(&self, area: Rect) -> Rect {
        self.rows(area)[2]
    }
    /// Map a pointer position to a visible header label. Dividers,
    /// collapsed labels and the body have no navigation target.
    #[must_use]
    pub fn hit_test(&self, area: Rect, pos: Position) -> Option<RouteHit> {
        let [path, tabs, _] = self.rows(area);
        if path.contains(pos) {
            self.path().crumb_at(path, pos).map(RouteHit::Crumb)
        } else if tabs.contains(pos) {
            self.tabs().tab_at(tabs, pos).map(RouteHit::Section)
        } else {
            None
        }
    }
    /// Use Left, Right, Home or End while the section strip has focus.
    #[must_use]
    pub fn key(&self, event: KeyEvent) -> Option<RouteHit> {
        self.tabs().key(event).map(RouteHit::Section)
    }
}

impl<W: Widget> Widget for RouteOutlet<'_, W> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let [path, tabs, body] = self.rows(area);
        if path.height != 0 {
            self.path().render(path, buf);
        }
        if tabs.height != 0 {
            self.tabs().render(tabs, buf);
        }
        if !body.is_empty() {
            self.body.render(body, buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstui_core::{KeyCode, KeyEventKind, KeyModifiers};
    #[test]
    fn mixed_widths_match_visible_crumbs_and_sections_after_clipping() {
        let path = ["α", "bb", "ccc", "dddd"].map(Line::raw);
        let sections = ["A", "BB", "CCC", "DDDD"].map(Line::raw);
        for active in 0..=4 {
            for w in 0..=32 {
                for h in 0..=3 {
                    let area = Rect::new(5, 7, w, h);
                    let outlet = RouteOutlet::new(&path, "body").sections(&sections, active);
                    let mut buf = Buffer::empty(area);
                    outlet.clone().render(area, &mut buf);
                    assert_eq!(outlet.content_area(area).height, h.saturating_sub(2));
                    for y in area.y..area.bottom() {
                        for x in area.x..area.right() {
                            let p = Position::new(x, y);
                            let symbol = buf.get(p).unwrap().symbol;
                            let hit = outlet.hit_test(area, p);
                            match y - area.y {
                                0 => assert_eq!(
                                    hit,
                                    "αbcd"
                                        .chars()
                                        .position(|c| c == symbol)
                                        .map(RouteHit::Crumb)
                                ),
                                1 if symbol == ' ' => {
                                    if let Some(RouteHit::Section(i)) = hit {
                                        assert!(i < 4);
                                    } else {
                                        assert_eq!(hit, None);
                                    }
                                }
                                1 => assert_eq!(
                                    hit,
                                    "ABCD"
                                        .chars()
                                        .position(|c| c == symbol)
                                        .map(RouteHit::Section)
                                ),
                                _ => assert_eq!(hit, None),
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn section_pads_scroll_and_keyboard_action_follow_selection() {
        let labels = ["Alpha", "Beta", "Gamma"].map(Line::raw);
        let area = Rect::new(3, 2, 7, 1);
        let t = RouteOutlet::new(&[], "").sections(&labels, 2);
        let mut buf = Buffer::empty(area);
        t.clone().render(area, &mut buf);
        for x in 3..10 {
            let p = Position::new(x, 2);
            assert_eq!(t.hit_test(area, p), Some(RouteHit::Section(2)));
            assert!(
                buf.get(p)
                    .unwrap()
                    .style()
                    .add_modifier
                    .contains(Modifier::REVERSED)
            );
        }
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        assert_eq!(t.key(key(KeyCode::Left)), Some(RouteHit::Section(1)));
        assert_eq!(t.key(key(KeyCode::Home)), Some(RouteHit::Section(0)));
        assert_eq!(t.key(key(KeyCode::End)), Some(RouteHit::Section(2)));
        let mut release = key(KeyCode::Left);
        release.kind = KeyEventKind::Release;
        assert_eq!(t.key(release), None);
        assert_eq!(t.key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT)), None);
    }
    #[test]
    fn nested_outlet_reserves_only_nonempty_rows() {
        let root = [Line::raw("Team")];
        let inner = [Line::raw("Room")];
        let outlet = RouteOutlet::new(&root, RouteOutlet::new(&inner, "Hi"));
        let area = Rect::new(0, 0, 6, 3);
        let mut buf = Buffer::empty(area);
        outlet.render(area, &mut buf);
        for (y, glyph) in ['T', 'R', 'H'].into_iter().enumerate() {
            assert_eq!(buf.get(Position::new(0, y as u16)).unwrap().symbol, glyph);
        }
        assert_eq!(RouteOutlet::new(&[], "").content_area(area), area);
    }
}
