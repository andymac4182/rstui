//! Record the topmost clickable node during preparation, using the same
//! scaled boxes and paint order as the renderer. Nothing is recorded
//! during ordinary drawing or for a document without links.
use super::{Kind, Node, Placed};
use crate::{Link, PreparedDiagram, mermaid::LinkRegion};
use rstui_core::Rect;
const BLANK: usize = usize::MAX;

#[derive(Default)]
pub(super) struct Targets {
    links: Vec<Link<'static>>,
    owners: Vec<usize>,
}

impl Targets {
    pub(super) fn place(&mut self, node: &Node<'_>, p: &Placed, width: usize, height: usize) {
        let owner = match node.kind {
            Kind::Link(url) if !url.is_empty() => {
                if self.owners.is_empty() {
                    self.owners.resize(width * height, BLANK);
                }
                let index = self.links.len();
                self.links
                    .push(Link::new(node.id.to_owned(), url.to_owned()));
                index
            }
            _ if self.owners.is_empty() => return,
            _ => BLANK,
        };
        // A group frames its members without covering the contents.
        let group = matches!(node.kind, Kind::Group { .. });
        for y in p.y..p.y + p.h {
            let x = y as usize * width + p.x as usize;
            let row = &mut self.owners[x..x + p.w as usize];
            if group && y > p.y && y + 1 < p.y + p.h {
                row[0] = BLANK;
                row[p.w as usize - 1] = BLANK;
            } else {
                row.fill(owner);
            }
        }
    }

    pub(super) fn finish(self, diagram: &mut PreparedDiagram<'_>) {
        if self.owners.is_empty() {
            return;
        }
        let width = usize::from(diagram.content_size().width);
        diagram.links = self.links;
        let regions = &mut diagram.regions;
        // Build horizontal runs and combine identical adjacent rows.
        // Only visible rectangles survive in the prepared document.
        for (y, row) in self.owners.chunks_exact(width).enumerate() {
            let mut x = 0;
            while x < row.len() {
                let index = row[x];
                let left = x;
                while x < row.len() && row[x] == index {
                    x += 1;
                }
                if index != BLANK {
                    regions.push(LinkRegion {
                        index,
                        rect: Rect::new(left as u16, y as u16, (x - left) as u16, 1),
                    });
                }
            }
        }
        regions.sort_unstable_by_key(|r| (r.index, r.rect.x, r.rect.width, r.rect.y));
        regions.dedup_by(|next, prev| {
            if prev.index == next.index
                && prev.rect.x == next.rect.x
                && prev.rect.width == next.rect.width
                && prev.rect.bottom() == next.rect.y
            {
                prev.rect.height += 1;
                true
            } else {
                false
            }
        });
        regions.sort_unstable_by_key(|r| (r.index, r.rect.y, r.rect.x));
    }
}
