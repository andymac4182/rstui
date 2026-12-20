//! Chart bounds and integer scales shared by bars, grids and flows.

use rstui_core::Rect;

pub(super) fn inner(area: Rect, block: Option<&crate::Block<'_>>) -> Rect {
    let mut rect = block.map_or(area, |block| block.inner(area));
    rect.width = rect.right() - rect.x;
    rect.height = rect.bottom() - rect.y;
    rect
}

/// Scale a share to whole units, rounding down. Inputs are sums of u64
/// counts, so the total can exceed u64::MAX. The usual product fits u128.
#[inline]
pub(super) fn share(value: u128, total: u128, units: u64) -> u64 {
    debug_assert!(value <= total && total > 0);
    if let Some(product) = value.checked_mul(u128::from(units)) {
        (product / total) as u64
    } else {
        large_share(value, total, units)
    }
}

// At very large totals find the largest k for which
// ceil(k * total / units) <= value. Divide first so neither product
// overflows. The search space is the screen resolution, not the data.
#[cold]
fn large_share(value: u128, total: u128, units: u64) -> u64 {
    let scale = u128::from(units);
    let (whole, rem) = (total / scale, total % scale);
    let (mut lo, mut hi) = (0u128, scale);
    while lo < hi {
        let k = (lo + hi).div_ceil(2);
        if whole * k + (rem * k).div_ceil(scale) <= value {
            lo = k;
        } else {
            hi = k - 1;
        }
    }
    lo as u64
}

/// Round a relative count to the nearest whole tile or eighth of a cell.
/// The intermediate has twice the requested resolution, so one division
/// suffices even when the count is exactly halfway between two tiles.
#[inline]
pub(super) fn rounded_share(value: u128, total: u128, units: u32) -> u32 {
    if total == 0 {
        return 0;
    }
    share(value, total, u64::from(units) * 2).div_ceil(2) as u32
}

#[inline]
pub(super) fn eighths(value: u128, ceiling: u128, span: u16) -> u64 {
    u64::from(rounded_share(
        value.min(ceiling),
        ceiling,
        u32::from(span) * 8,
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wide_shares_clamp_and_round_at_the_true_midpoint() {
        let m = u128::MAX;
        assert_eq!(share(m, m, 65535), 65535);
        assert_eq!(share(m - 1, m, 65535), 65534);
        assert_eq!(share(m / 2, m, 40), 19);
        assert_eq!(share(m / 2 + 1, m, 40), 20);
        for total in 1..100u128 {
            for value in 0..=total {
                for span in [1, 2, 19, 65_535] {
                    assert_eq!(
                        eighths(value, total, span),
                        ((value * u128::from(span) * 8 + total / 2) / total) as u64
                    );
                    assert_eq!(
                        large_share(value, total, u64::from(span)),
                        (value * u128::from(span) / total) as u64
                    );
                }
            }
        }
    }
}
