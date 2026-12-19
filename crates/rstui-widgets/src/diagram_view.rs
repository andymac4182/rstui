//! Transparent diagram layers for caller-owned, movable or scrolling panels.
use crate::{
    Block, Link,
    mermaid::LinkRegion,
    raster_cache::{Raster, Target},
};
use rstui_core::{Buffer, Position, Rect, Size, Style, Widget};

/// The fixed layout and painted cells of one diagram. Build this once on
/// source, size or theme changes. Drawing, panning, highlighting and looking
/// up a link need no shared cache. Only the optional block can borrow data.
///
/// ```
/// use rstui_core::{Buffer, Rect, Size, Style, Modifier, Widget};
/// use rstui_widgets::{Mermaid, Block};
/// let diagram = Mermaid::new("graph LR\n  A[Queue] --> B[Worker]\n  click B \"https://example.org\"")
///     .block(Block::bordered()).prepare(Size::new(160, 40));
/// let area = Rect::new(3, 2, 64, 14);
/// let mut buf = Buffer::empty(area);
/// let view = diagram.view().highlight_link(0, Style::new().add_modifier(Modifier::BOLD));
/// if let Some(offset) = view.reveal_link(0, area) {
///     view.offset(offset).render(area, &mut buf);
/// }
/// ```
pub struct PreparedDiagram<'a> {
    raster: Raster,
    block: Option<Block<'a>>,
    style: Style,
    pub(crate) links: Vec<Link<'static>>,
    pub(crate) regions: Vec<LinkRegion>,
}

impl<'a> PreparedDiagram<'a> {
    pub(crate) fn record(
        size: Size,
        block: Option<Block<'a>>,
        style: Style,
        draw: impl FnOnce(Rect, &mut dyn Target),
    ) -> Self {
        let outer = Rect::from_size(size);
        let inner = block.as_ref().map_or(outer, |b| b.inner(outer));
        Self {
            raster: Raster::record(inner.size(), draw),
            style,
            block,
            links: Vec::new(),
            regions: Vec::new(),
        }
    }

    /// Prepared content size, excluding any surrounding block.
    #[must_use]
    pub fn content_size(&self) -> Size {
        self.raster.size
    }

    /// Prepared click targets in source order. Mermaid flowcharts expose
    /// click directives. JSON Canvas exposes link node IDs and their URLs.
    /// The application decides how to handle them.
    #[must_use]
    pub fn links(&self) -> &[Link<'static>] {
        &self.links
    }

    /// Borrow this layer for one frame, initially at the top left.
    #[must_use]
    pub fn view(&self) -> DiagramView<'_> {
        DiagramView {
            diagram: self,
            offset: Position::new(0, 0),
            highlight: None,
        }
    }
}

/// A viewport over a [PreparedDiagram]. The border stays in place when the
/// contents scroll. A larger viewport adds space at the right and bottom.
/// Prepare a new layout to reflow or re-center the contents.
#[derive(Clone, Copy)]
pub struct DiagramView<'a> {
    diagram: &'a PreparedDiagram<'a>,
    offset: Position,
    highlight: Option<(usize, Style)>,
}

impl DiagramView<'_> {
    /// Pan in content cells. Overscroll is clamped independently on each axis.
    #[must_use]
    pub fn offset(mut self, offset: impl Into<Position>) -> Self {
        self.offset = offset.into();
        self
    }

    /// Patch the visible part of the selected link after drawing its node.
    #[must_use]
    pub fn highlight_link(mut self, index: usize, style: Style) -> Self {
        self.highlight = Some((index, style));
        self
    }

    fn inner(&self, area: Rect) -> Rect {
        let inner = self.diagram.block.as_ref().map_or(area, |b| b.inner(area));
        inner.intersection(area)
    }

    /// Largest useful horizontal and vertical offsets, in cells.
    #[must_use]
    pub fn max_offset(&self, area: Rect) -> Position {
        let size = self.diagram.content_size();
        let inner = self.inner(area);
        Position::new(
            size.width.saturating_sub(inner.width),
            size.height.saturating_sub(inner.height),
        )
    }

    /// The portion of the content visible in this frame, in content coordinates.
    #[must_use]
    pub fn window(&self, area: Rect) -> Rect {
        let limit = self.max_offset(area);
        let size = self.diagram.content_size();
        Rect::new(
            self.offset.x.min(limit.x),
            self.offset.y.min(limit.y),
            size.width - limit.x,
            size.height - limit.y,
        )
    }

    fn nodes(&self, index: usize) -> &[LinkRegion] {
        let regions = &self.diagram.regions;
        let i = regions.partition_point(|r| r.index < index);
        let len = regions[i..].partition_point(|r| r.index == index);
        &regions[i..i + len]
    }

    /// Smallest pan to reveal a known target. An oversized node aligns
    /// with the top or left edge. Returns `None` for a missing node or an
    /// empty viewport.
    #[must_use]
    pub fn reveal_link(&self, index: usize, area: Rect) -> Option<Position> {
        let window = self.window(area);
        if window.is_empty() {
            return None;
        }
        self.nodes(index)
            .iter()
            .map(|r| {
                let target = r.rect;
                Position::new(
                    window
                        .x
                        .max(target.right().saturating_sub(window.width))
                        .min(target.x),
                    window
                        .y
                        .max(target.bottom().saturating_sub(window.height))
                        .min(target.y),
                )
            })
            .min_by_key(|offset| {
                u32::from(offset.x.abs_diff(window.x)) + u32::from(offset.y.abs_diff(window.y))
            })
    }

    /// Visible link rectangles in screen coordinates, in source order.
    /// One JSON Canvas link can span several disjoint rectangles when
    /// partially covered by another node.
    pub fn link_regions(&self, area: Rect) -> impl Iterator<Item = LinkRegion> + '_ {
        let inner = self.inner(area);
        let window = self.window(area);
        self.diagram.regions.iter().filter_map(move |r| {
            project(r.rect, inner, window).map(|rect| LinkRegion {
                index: r.index,
                rect,
            })
        })
    }

    /// Hit-test the same translated, clipped node boxes the view uses.
    #[must_use]
    pub fn link_at(&self, position: Position, area: Rect) -> Option<usize> {
        self.link_regions(area)
            .find(|r| r.rect.contains(position))
            .map(|r| r.index)
    }
}

fn project(node: Rect, inner: Rect, window: Rect) -> Option<Rect> {
    let hit = node.intersection(window);
    (!hit.is_empty()).then(|| {
        Rect::new(
            inner.x + (hit.x - window.x),
            inner.y + (hit.y - window.y),
            hit.width,
            hit.height,
        )
    })
}

impl Widget for DiagramView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        if let Some(block) = &self.diagram.block {
            block.render_ref(area, buf);
        }
        let inner = self.inner(area);
        if inner.is_empty() {
            return;
        }
        let window = self.window(area);
        buf.set_style(inner, self.diagram.style);
        self.diagram.raster.replay(inner, window.position(), buf);
        if let Some((index, style)) = self.highlight {
            for target in self.nodes(index) {
                if let Some(hit) = project(target.rect, inner, window) {
                    buf.set_style(hit, style);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
