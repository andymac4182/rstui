//! Intrinsic terminal sizes shared by layout, scrolling and pointer routing.

use super::{Buffer, CrossAlign, Direction, Justify, Rect, UiNode};
use rstui_widgets::RenderCache;

fn cells(text: &str) -> usize {
    if text.is_ascii() {
        text.len()
    } else {
        text.chars().count()
    }
}

fn width(text: &str) -> usize {
    text.split('\n').map(cells).max().unwrap_or(0)
}

// Number of columns and logical lines in a sequence of styled runs.
// Track a word across adjacent spans without allocating their concatenation.
fn text_size(spans: &[(String, rstui_core::Style)]) -> (usize, u16) {
    let (mut longest, mut line, mut rows) = (0usize, 0usize, 1u16);
    for (run, _) in spans {
        for c in run.chars() {
            if c == '\n' {
                longest = longest.max(line);
                line = 0;
                rows = rows.saturating_add(1);
            } else {
                line += 1;
            }
        }
    }
    (longest.max(line).max(1), rows)
}

impl UiNode {
    /// Preferred width in cells before wrapping, clamped to the terminal
    /// coordinate range. A line break in one span resets the cursor for the next.
    #[must_use]
    pub fn measure_width(&self) -> u16 {
        let cols = match self {
            Self::Row { children, .. } => children
                .iter()
                .map(|c| usize::from(c.measure_width()))
                .fold(0, usize::saturating_add),
            Self::Column { children, .. } | Self::Stack(children) => children
                .iter()
                .map(|c| usize::from(c.measure_width()))
                .max()
                .unwrap_or(1),
            Self::Card { child, title } => {
                usize::from(child.measure_width()).max(title.as_deref().map_or(0, cells)) + 2
            }
            Self::Scroll { child, .. } => usize::from(child.measure_width()),
            Self::Divider { vertical, label } => {
                if *vertical {
                    1
                } else {
                    label.as_deref().map_or(1, |s| cells(s) + 3)
                }
            }
            Self::Spacer => 1,
            Self::Text { spans, .. } => text_size(spans).0,
            Self::Markdown(source) => width(source),
            Self::Button { label, .. } => cells(label),
            Self::Link { label, href, .. } => cells(if label.is_empty() { href } else { label }),
            Self::Badge { label, .. } => cells(label) + 2,
            Self::Gauge { label, .. } => label.as_deref().map_or(0, cells).max(10),
            Self::Spinner { label, .. } => label.as_deref().map_or(1, |s| cells(s) + 2),
            Self::KeyValue(rows) => {
                let key = rows.iter().map(|r| cells(&r.key)).max().unwrap_or(0);
                let value = rows.iter().map(|r| cells(&r.value)).max().unwrap_or(0);
                (key + value + 2).max(2 * key)
            }
            Self::StatusLine { text, .. } => cells(text) + 2,
            Self::TextField {
                label,
                value,
                placeholder,
                ..
            } => cells(label) + 2 + cells(if value.is_empty() { placeholder } else { value }),
            Self::Checkbox { label, .. } => cells(label) + 4,
            Self::Media { kind, alt } => {
                cells(kind) + 2 + if alt.is_empty() { 0 } else { cells(alt) + 2 }
            }
            Self::Chart { cols, .. } => {
                if *cols == 0 {
                    24
                } else {
                    *cols
                }
            }
            Self::Placeholder(what) => {
                if what.is_empty() {
                    13
                } else {
                    15 + cells(what)
                }
            }
        };
        cols.clamp(1, usize::from(u16::MAX)) as u16
    }

    // Most rows contain single-line controls and short labels. When all
    // preferred widths fit, measuring those spans already gives their full
    // height. A constrained row still uses exactly the drawing algorithm.
    fn unwrapped_height(children: &[Self], width: u16) -> Option<u16> {
        let mut remaining = usize::from(width);
        let mut height = 1;
        for child in children {
            let (cols, rows) = match child {
                Self::Text { spans, .. } => text_size(spans),
                Self::Markdown(_)
                | Self::Column { .. }
                | Self::Row { .. }
                | Self::Card { .. }
                | Self::Scroll { .. }
                | Self::Stack(_) => return None,
                _ => (
                    usize::from(child.measure_width()),
                    child.measure_height(width),
                ),
            };
            remaining = remaining.checked_sub(cols)?;
            height = height.max(rows);
        }
        Some(height)
    }

    pub(super) fn row_height(children: &[Self], justify: Justify, width: u16) -> u16 {
        if let Some(height) = Self::unwrapped_height(children, width) {
            return height;
        }
        let mut height = 1;
        slots(
            children,
            justify,
            width,
            Self::measure_width,
            true,
            |node, _, cols| {
                height = height.max(node.measure_height(cols));
            },
        );
        height
    }

    pub(super) fn column_width(&self, align: CrossAlign, width: u16) -> u16 {
        if align == CrossAlign::Stretch {
            width
        } else {
            self.measure_width().min(width)
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_axis(
        children: &[Self],
        justify: Justify,
        align: CrossAlign,
        direction: Direction,
        area: Rect,
        buf: &mut Buffer,
        hits: &mut dyn FnMut(&str, Rect),
    ) {
        let horizontal = direction == Direction::Horizontal;
        let length = if horizontal { area.width } else { area.height };
        let measure = |child: &Self| {
            if horizontal {
                child.measure_width()
            } else {
                child.measure_height(child.column_width(align, area.width))
            }
        };
        slots(
            children,
            justify,
            length,
            measure,
            horizontal,
            |child, offset, len| {
                let rect = if horizontal {
                    let height = if align == CrossAlign::Stretch {
                        area.height
                    } else {
                        child.measure_height(len).min(area.height)
                    };
                    let y = cross_offset(align, area.height - height);
                    Rect::new(area.x + offset, area.y + y, len, height)
                } else {
                    let width = child.column_width(align, area.width);
                    let x = cross_offset(align, area.width - width);
                    Rect::new(area.x + x, area.y + offset, width, len)
                };
                child.paint(rect, buf, hits);
            },
        );
    }
}

fn cross_offset(align: CrossAlign, extra: u16) -> u16 {
    match align {
        CrossAlign::Start | CrossAlign::Stretch => 0,
        CrossAlign::Center => extra / 2,
        CrossAlign::End => extra,
    }
}

// Clip overflowing vertical content along the scroll axis. In a narrow
// row, shrink the widest items first so short labels and buttons survive.
// An item takes at least one cell. No item past `length` can be visible.
fn slots(
    children: &[UiNode],
    justify: Justify,
    length: u16,
    measure: impl Fn(&UiNode) -> u16,
    horizontal: bool,
    mut place: impl FnMut(&UiNode, u16, u16),
) {
    let count = children.len().min(usize::from(length));
    if count == 0 {
        return;
    }
    let children = &children[..count];
    let springs = children
        .iter()
        .filter(|c| matches!(c, UiNode::Spacer))
        .count();
    if !horizontal && justify == Justify::Start && springs == 0 {
        let mut pos = 0;
        for child in children {
            let size = measure(child).min(length - pos);
            place(child, pos, size);
            pos += size;
            if pos == length {
                break;
            }
        }
        return;
    }
    let mut distribute = |sizes: &mut [u16]| {
        let mut total = 0u32;
        for (size, child) in sizes.iter_mut().zip(children) {
            *size = measure(child).min(length);
            total += u32::from(*size);
        }
        if horizontal && total > u32::from(length) {
            shrink(sizes, length);
        }
        let extra = u64::from(u32::from(length).saturating_sub(total));
        let n = count as u64;
        let mut used = 0;
        let mut spring = 0u64;
        for (i, (child, &size)) in children.iter().zip(sizes.iter()).enumerate() {
            if used == length {
                break;
            }
            let i = i as u64;
            let (before, after) = if springs != 0 {
                // Spacers absorb slack before the main alignment applies.
                let before = spring * extra / springs as u64;
                if matches!(child, UiNode::Spacer) {
                    spring += 1;
                }
                (0, spring * extra / springs as u64 - before)
            } else {
                match justify {
                    Justify::Start => (0, 0),
                    Justify::Center => (extra / 2, 0),
                    Justify::End => (extra, 0),
                    Justify::SpaceBetween => (i * extra / (n - 1).max(1), 0),
                    Justify::SpaceEvenly => ((i + 1) * extra / (n + 1), 0),
                    Justify::SpaceAround => ((2 * i + 1) * extra / (2 * n), 0),
                    Justify::Stretch => (0, (i + 1) * extra / n - i * extra / n),
                }
            };
            let pos = used + before as u16;
            let len = (size + after as u16).min(length - pos);
            place(child, pos, len);
            used += len;
        }
    };
    const INLINE: usize = 32;
    if count <= INLINE {
        distribute(&mut [0; INLINE][..count]);
    } else {
        #[derive(Default)]
        struct Lengths(Vec<u16>);
        RenderCache::with_scratch(|storage: &mut Lengths| {
            storage.0.resize(count, 0);
            distribute(&mut storage.0);
        });
    }
}

// Find the largest common cap that fits. Assign any remainder to
// still-clipped children in source order, one cell per child.
fn shrink(sizes: &mut [u16], length: u16) {
    let mut low = 1;
    let mut high = length;
    let total = |cap: u16| sizes.iter().map(|&v| u32::from(cap.min(v))).sum::<u32>();
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        if total(mid) > u32::from(length) {
            high = mid - 1;
        } else {
            low = mid;
        }
    }
    let mut remainder = u32::from(length) - total(low);
    for size in sizes {
        if *size > low {
            let bump = remainder > 0;
            *size = low + u16::from(bump);
            remainder -= u32::from(bump);
        }
    }
}
