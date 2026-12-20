//! `packet-beta` Mermaid diagram renderer.
//!
//! Mermaid's *packet* diagram draws an RFC-style network packet: a bit-index
//! ruler across the top and a row of fields below, each field spanning the bit
//! columns it occupies and wrapping onto further rows when it crosses the
//! row's bit width. The dispatcher in [`super`] routes a `packet-beta` (or
//! `packet`) source here; this module owns the hand-written line parser, the
//! deterministic integer column layout, and the [`Surface`] render the shared
//! blit centres into `area`.
//!
//! # Supported subset
//!
//! Each body line declares one field by its bit range and a quoted label:
//!
//! * `0-15: "Source Port"` — an inclusive bit range.
//! * `32: "Flag"` — a single bit.
//! * `+16: "Field"` — *new syntax*: 16 bits starting at the running cursor.
//! * `+1: "Bit"` — a single bit from the cursor.
//!
//! The bits-per-row defaults to Mermaid's `32` and can be overridden by a
//! `bits N` / `packetBits N` directive.
//!
//! # Leniency
//!
//! A malformed line is skipped, never a panic. A source with no fields falls
//! back to [`super::diagram_placeholder`]. A field that runs past the row
//! width is split across rows; everything is integer arithmetic so the image
//! is a stable snapshot.

use crate::inline_vec::InlineVec;
use crate::raster_cache::Target;
use rstui_core::{Rect, Style};

use super::MermaidTheme;
use super::draw::{BoxStyle, Surface};

/// One parsed packet field: an inclusive bit range and its label.
#[derive(Debug, Clone, Default)]
struct Field<'a> {
    /// First bit (inclusive).
    start: i32,
    /// Last bit (inclusive).
    end: i32,
    /// The field label.
    label: &'a str,
}

/// The parsed packet: its fields and the bits drawn per row.
#[derive(Debug)]
struct Packet<'a> {
    /// Fields in source order.
    fields: InlineVec<Field<'a>, 32>,
    /// Bits per rendered row (Mermaid default `32`).
    bits_per_row: i32,
}

/// Removes one layer of surrounding single/double quotes (and trims).
fn unquote(s: &str) -> &str {
    let t = s.trim();
    let t = t
        .strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .or_else(|| t.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')))
        .unwrap_or(t);
    t.trim()
}

/// Parses `packet-beta` body lines into a [`Packet`], tracking a running bit
/// cursor for the `+N` relative syntax.
fn parse(src: &str) -> Packet<'_> {
    let mut p = Packet {
        fields: InlineVec::default(),
        bits_per_row: 32,
    };
    let mut cursor = 0i32;
    for line in super::source::body(src, &["packet-beta", "packet"]).map(str::trim) {
        // `bits N` / `packetBits N` directive.
        if let Some(rest) = ["bits", "packetbits"].iter().find_map(|key| {
            let (prefix, rest) = line.split_at_checked(key.len())?;
            prefix.eq_ignore_ascii_case(key).then_some(rest)
        }) {
            if let Ok(n) = rest.trim().parse::<i32>() {
                if n >= 1 {
                    p.bits_per_row = n;
                }
                continue;
            }
        }
        let Some((spec, rest)) = line.split_once(':') else {
            continue;
        };
        let spec = spec.trim();
        let label = unquote(rest);
        if label.is_empty() {
            continue;
        }
        if let Some(rel) = spec.strip_prefix('+') {
            // Relative: `+N` is N bits from the cursor.
            let Ok(n) = rel.trim().parse::<i32>() else {
                continue;
            };
            if n < 1 {
                continue;
            }
            let start = cursor;
            let end = cursor.saturating_add(n - 1);
            cursor = end.saturating_add(1);
            p.fields.push(Field { start, end, label });
        } else if let Some((a, b)) = spec.split_once('-') {
            // Absolute range `A-B`.
            let (Ok(a), Ok(b)) = (a.trim().parse::<i32>(), b.trim().parse::<i32>()) else {
                continue;
            };
            let (start, end) = if a <= b { (a, b) } else { (b, a) };
            cursor = end.saturating_add(1);
            p.fields.push(Field { start, end, label });
        } else if let Ok(bit) = spec.parse::<i32>() {
            // Single absolute bit `N`.
            cursor = bit.saturating_add(1);
            p.fields.push(Field {
                start: bit,
                end: bit,
                label,
            });
        }
    }
    p
}

/// Width in surface cells of one bit column (two glyphs reads as a clear,
/// classic packet grid).
const BIT_W: i32 = 2;
/// Rows a single packet line occupies: a top rule row, a label row, a bottom
/// rule row.
const ROW_H: i32 = 3;

/// Renders a `packet-beta` Mermaid diagram from `src` into `area`.
pub(crate) fn render(
    src: &str,
    area: Rect,
    buf: &mut dyn Target,
    base: Style,
    theme: &MermaidTheme,
) {
    if area.is_empty() {
        return;
    }
    let p = parse(src);
    if p.fields.is_empty() {
        super::diagram_placeholder("packet", "no fields", area, buf, base, theme);
        return;
    }
    let bpr = p.bits_per_row.max(1);

    // Only visit visible rows. A field at bit 1,000,000,000 must not
    // generate millions of temporary segments or a screen-sized grid
    // for every intervening row. Use logical extents for centring.
    let ruler_h = 2;
    let max_row = p
        .fields
        .iter()
        .map(|f| f.end.max(0) / bpr)
        .max()
        .unwrap_or(0)
        .min(i32::from(area.height) / ROW_H);
    let w = bpr
        .saturating_mul(BIT_W)
        .saturating_add(7)
        .min(i32::from(area.width));
    let h = (ruler_h + (max_row + 1) * ROW_H).min(i32::from(area.height));
    if w == 0 || h == 0 {
        return;
    }
    Surface::with(w, h, |mut s| {
        let border = base.patch(theme.node_border);
        let label = base.patch(theme.node_label);
        let edge = base.patch(theme.edge);
        let off = base.patch(theme.edge_label);

        // Left margin holds the byte/bit offset of each row.
        let ox = 6;

        // Bit-index ruler: the baseline first, then a tick every 8 bits (plus the
        // row-width endpoint) painted *over* it so the ticks survive.
        s.hline(ox, 1, w - ox, '─', edge);
        for b in (0..=bpr.min(w / BIT_W + 10)).step_by(8) {
            let x = ox + b * BIT_W;
            let txt = rstui_core::format_inline!("{b}");
            s.text(x - (txt.chars().count() as i32 - 1).max(0), 0, &txt, edge);
            s.set(x, 1, '┬', edge);
        }
        if bpr % 8 != 0 && bpr <= w / BIT_W + 10 {
            let x = ox + bpr * BIT_W;
            let txt = rstui_core::format_inline!("{bpr}");
            s.text(x - (txt.chars().count() as i32 - 1), 0, &txt, edge);
            s.set(x, 1, '┬', edge);
        }

        // Each packet row: its field boxes and a left-margin offset label.
        for row in 0..=max_row {
            let y = ruler_h + row * ROW_H;
            let bit0 = row * bpr;
            // Byte/bit offset of the row start.
            let lbl = if bit0 % 8 == 0 {
                rstui_core::format_inline!("B{}", bit0 / 8)
            } else {
                rstui_core::format_inline!("b{bit0}")
            };
            s.text(0, y + 1, &lbl, off);

            let last = bit0.saturating_add(bpr - 1);
            for field in &p.fields {
                let first = field.start.max(0);
                let end = field.end.max(first);
                if end < bit0 || first > last {
                    continue;
                }
                let bit = first.max(bit0);
                let c0 = bit - bit0;
                if c0 > w / BIT_W {
                    continue;
                }
                let x = ox + c0 * BIT_W;
                let bw = (end.min(last) - bit + 1)
                    .saturating_mul(BIT_W)
                    .min(i32::MAX - x - 1)
                    + 1;
                let kind = if bit == first {
                    BoxStyle::Square
                } else {
                    // A continuation of a wrapped field: a softer border.
                    BoxStyle::Round
                };
                s.labeled_box(x, y, bw, ROW_H, kind, field.label, border, label);
                // The field's leading bit index on the box's top edge.
                let idx = rstui_core::format_inline!("{bit}");
                s.text_clipped(x + 1, y, &idx, (bw - 2).max(0), edge);
            }
        }

        s.blit(area, buf, base);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mermaid;
    use rstui_core::{Position, Widget};

    /// Renders `widget` into a fresh `width`×`height` buffer and returns the
    /// glyphs as one newline-terminated line per row.
    fn lines<W: Widget>(widget: W, width: u16, height: u16) -> String {
        let mut buf = rstui_core::Buffer::empty(Rect::new(0, 0, width, height));
        widget.render(buf.area(), &mut buf);
        let mut out = String::new();
        for y in 0..height {
            for x in 0..width {
                out.push(buf.get(Position::new(x, y)).unwrap().symbol);
            }
            out.push('\n');
        }
        out
    }

    // --- Parser -----------------------------------------------------------

    #[test]
    fn huge_ranges_only_visit_visible_cells() {
        let packet = Mermaid::new("packet-beta\nbits 2147483647\n0-2147483647: Huge\n");
        let wide = lines(packet, 80, 12);
        assert!(wide.contains("B0"));
        let packet = Mermaid::new("packet-beta\nbits 1\n0-2147483647: Tall\n");
        let tall = lines(packet, 80, 12);
        assert!(tall.contains("b1"));
        assert!(tall.contains("b2"));
    }

    #[test]
    fn parses_absolute_ranges() {
        let p = parse("packet-beta\n0-15: \"Source Port\"\n16-31: \"Dest Port\"");
        assert_eq!(p.fields.len(), 2);
        assert_eq!((p.fields[0].start, p.fields[0].end), (0, 15));
        assert_eq!(p.fields[0].label, "Source Port");
        assert_eq!((p.fields[1].start, p.fields[1].end), (16, 31));
        assert_eq!(p.bits_per_row, 32);
    }

    #[test]
    fn parses_single_bit() {
        let p = parse("packet-beta\n32: \"Flag\"");
        assert_eq!(p.fields.len(), 1);
        assert_eq!((p.fields[0].start, p.fields[0].end), (32, 32));
        assert_eq!(p.fields[0].label, "Flag");
    }

    #[test]
    fn parses_relative_plus_syntax() {
        let p = parse("packet\n+16: \"A\"\n+16: \"B\"\n+1: \"C\"");
        assert_eq!(p.fields.len(), 3);
        assert_eq!((p.fields[0].start, p.fields[0].end), (0, 15));
        assert_eq!((p.fields[1].start, p.fields[1].end), (16, 31));
        assert_eq!((p.fields[2].start, p.fields[2].end), (32, 32));
    }

    #[test]
    fn relative_continues_after_absolute() {
        let p = parse("packet-beta\n0-7: \"X\"\n+8: \"Y\"");
        assert_eq!((p.fields[1].start, p.fields[1].end), (8, 15));
    }

    #[test]
    fn bits_directive_overrides_default() {
        let p = parse("packet-beta\nbits 16\n0-15: \"Word\"");
        assert_eq!(p.bits_per_row, 16);
        assert_eq!(p.fields.len(), 1);
    }

    #[test]
    fn reversed_range_is_normalised() {
        let p = parse("packet-beta\n31-16: \"R\"");
        assert_eq!((p.fields[0].start, p.fields[0].end), (16, 31));
    }

    #[test]
    fn lenient_skips_bad_lines_no_panic() {
        let p = parse("packet-beta\ngarbage\n0-3: \"Ok\"\nxx-yy: \"bad\"\n%% c");
        assert_eq!(p.fields.len(), 1);
        assert_eq!(p.fields[0].label, "Ok");
    }

    #[test]
    fn skips_frontmatter_and_comments() {
        let p = parse("---\ntitle: T\n---\npacket-beta\n%% hi\n0-7: \"H\"");
        assert_eq!(p.fields.len(), 1);
        assert_eq!(p.fields[0].label, "H");
    }

    // --- Render snapshots -------------------------------------------------

    #[test]
    fn empty_source_renders_placeholder() {
        let out = lines(Mermaid::new("packet-beta"), 40, 3);
        assert!(out.contains("mermaid"), "{out}");
        assert!(out.contains("packet"));
    }

    #[test]
    fn no_fields_renders_placeholder() {
        let out = lines(Mermaid::new("packet-beta\nbits 16"), 40, 3);
        assert!(out.contains("no fields"), "{out}");
    }

    #[test]
    fn single_field_snapshot_has_box_and_label() {
        let out = lines(Mermaid::new("packet-beta\nbits 8\n0-7: \"Byte\""), 30, 6);
        assert!(out.contains("Byte"), "{out}");
        assert!(out.contains('┌') && out.contains('┘'), "{out}");
        // Ruler tick at bit 0.
        assert!(out.contains('┬'), "{out}");
    }

    #[test]
    fn two_fields_share_a_row() {
        let out = lines(
            Mermaid::new("packet-beta\nbits 8\n0-3: \"Hi\"\n4-7: \"Lo\""),
            30,
            6,
        );
        assert!(out.contains("Hi") && out.contains("Lo"), "{out}");
        let top = out.lines().find(|r| r.contains('┌')).unwrap();
        assert_eq!(top.matches('┌').count(), 2, "{out}");
    }

    #[test]
    fn field_wrapping_rows_splits_into_two_boxes() {
        // 0-15 with 8 bits/row spans two rows.
        let out = lines(Mermaid::new("packet-beta\nbits 8\n0-15: \"Wide\""), 30, 9);
        // The continuation row uses the rounded border.
        assert!(out.contains('╭') || out.contains('╰'), "{out}");
        assert!(out.matches("Wide").count() >= 2, "{out}");
    }

    #[test]
    fn offset_labels_are_drawn() {
        let out = lines(
            Mermaid::new("packet-beta\nbits 8\n0-7: \"A\"\n8-15: \"B\""),
            30,
            9,
        );
        assert!(out.contains("B0"), "byte0 offset missing:\n{out}");
        assert!(out.contains("B1"), "byte1 offset missing:\n{out}");
    }

    #[test]
    fn tiny_area_does_not_panic_and_clips() {
        let out = lines(Mermaid::new("packet-beta\n0-31: \"X\""), 5, 2);
        assert_eq!(out.lines().count(), 2);
    }

    #[test]
    fn one_by_one_area_is_safe() {
        let _ = lines(Mermaid::new("packet-beta\n0-7: \"X\""), 1, 1);
    }
}
