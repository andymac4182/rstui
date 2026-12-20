//! Shared grid for the headless benchmarks and example drivers.

use rstui_core::Size;
use std::sync::OnceLock;

fn parse(s: &str) -> Option<Size> {
    let (w, h) = s.split_once('x')?;
    let size = Size::new(w.parse().ok()?, h.parse().ok()?);
    (size.width >= 80
        && size.height >= 24
        && size.width < u16::MAX
        && size.height < u16::MAX
        && u32::from(size.width) * u32::from(size.height) <= 1_000_000)
        .then_some(size)
}

pub(crate) fn size() -> Size {
    static SIZE: OnceLock<Size> = OnceLock::new();
    *SIZE.get_or_init(|| {
        let grid = std::env::var("RSTUI_BENCH_SIZE").unwrap_or_else(|_| "400x120".into());
        parse(&grid).expect(
            "RSTUI_BENCH_SIZE must be COLSxROWS, at least 80x24 and at most one million cells",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_terminal_grids_and_rejects_pixel_sizes() {
        assert_eq!(parse("284x92"), Some(Size::new(284, 92)));
        assert_eq!(parse("400x120"), Some(Size::new(400, 120)));
        assert_eq!(parse("1000x1000"), Some(Size::new(1000, 1000)));
        assert_eq!(parse("1001x1000"), None);
        assert_eq!(parse("79x120"), None);
        assert_eq!(parse("400x23"), None);
        assert_eq!(parse("3456x2234"), None);
        assert_eq!(parse("0x21"), None);
        assert_eq!(parse("80"), None);
    }
}
