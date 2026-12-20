//! Word highlighting for both the streaming and the owned diff layouts.
//!
//! Only the two character masks need to survive a comparison. Short token
//! sequences use one flat score table. Larger pairs split at the exact
//! midpoint of the optimal path and reuse two rows of the same workspace.

use super::INTRA_LINE_MAX;
use std::ops::Range;

const TABLE: usize = 4096;
const _: () = assert!(INTRA_LINE_MAX <= u16::MAX as usize && 2 * (INTRA_LINE_MAX + 1) <= TABLE);

#[derive(Debug, Default, Clone, Copy)]
struct Token {
    byte: u16,
    len: u16,
    start: u16,
}

#[derive(Clone, Copy)]
struct Words<'a> {
    src: &'a str,
    tokens: &'a [Token],
}

impl<'a> Words<'a> {
    fn new(src: &'a str, tmp: &'a mut [Token]) -> Self {
        let mut n = 0;
        let mut chars = src.char_indices().enumerate().peekable();
        while let Some((start, (byte, ch))) = chars.next() {
            let cls = class(ch);
            if cls != 2 {
                while chars.next_if(|(_, (_, c))| class(*c) == cls).is_some() {}
            }
            let end = chars.peek().map_or(src.len(), |(_, (b, _))| *b);
            tmp[n] = Token {
                byte: byte as u16,
                len: (end - byte) as u16,
                start: start as u16,
            };
            n += 1;
        }
        Self {
            src,
            tokens: &tmp[..n],
        }
    }

    fn slice(self, range: Range<usize>) -> Self {
        Self {
            src: self.src,
            tokens: &self.tokens[range],
        }
    }

    fn text(self, i: usize) -> &'a str {
        let t = self.tokens[i];
        let start = usize::from(t.byte);
        &self.src[start..start + usize::from(t.len)]
    }

    fn mark(self, i: usize, mask: &mut [bool]) {
        let start = usize::from(self.tokens[i].start);
        let len = self.text(i).chars().count();
        mask[start..start + len].fill(true);
    }
}

fn class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

pub(super) fn compare(d: &str, a: &str, dm: &mut [bool], am: &mut [bool]) {
    debug_assert!(d.len().max(a.len()) <= INTRA_LINE_MAX);
    if d == a {
        return;
    }
    if d.len().max(a.len()) <= 128 {
        tokens::<128>(d, a, dm, am)
    } else {
        tokens::<INTRA_LINE_MAX>(d, a, dm, am)
    }
}

// Keep the large case off the normal render stack.
#[inline(never)]
fn tokens<const N: usize>(d: &str, a: &str, dm: &mut [bool], am: &mut [bool]) {
    let mut left = [Token::default(); N];
    let mut right = [Token::default(); N];
    solve(
        Words::new(d, &mut left),
        Words::new(a, &mut right),
        dm,
        am,
        &mut [0; TABLE],
    );
}

fn solve(d: Words<'_>, a: Words<'_>, dm: &mut [bool], am: &mut [bool], tmp: &mut [u16]) {
    let (n, m) = (d.tokens.len(), a.tokens.len());
    let stride = m + 1;
    if (n + 1) * stride > tmp.len() {
        // Each side fits in one score row. Track where the same
        // deletion-first walk would enter the middle row, including
        // ties. No quadratic table or recursive scratch allocations.
        let mid = n / 2;
        let j = crossing(d, a, mid, tmp);
        solve(d.slice(0..mid), a.slice(0..j), dm, am, tmp);
        solve(d.slice(mid..n), a.slice(j..m), dm, am, tmp);
        return;
    }
    let dp = &mut tmp[..(n + 1) * stride];
    dp[n * stride..].fill(0);
    for x in (0..n).rev() {
        let here = d.text(x);
        let p = x * stride;
        dp[p + m] = 0;
        for y in (0..m).rev() {
            let k = p + y;
            dp[k] = if here == a.text(y) {
                dp[k + stride + 1] + 1
            } else {
                dp[k + stride].max(dp[k + 1])
            };
        }
    }
    let (mut x, mut y) = (0, 0);
    while x < n && y < m {
        if d.text(x) == a.text(y) {
            x += 1;
            y += 1;
        } else if dp[(x + 1) * stride + y] >= dp[x * stride + y + 1] {
            d.mark(x, dm);
            x += 1;
        } else {
            a.mark(y, am);
            y += 1;
        }
    }
    for i in x..n {
        d.mark(i, dm);
    }
    for i in y..m {
        a.mark(i, am);
    }
}

fn crossing(d: Words<'_>, a: Words<'_>, mid: usize, tmp: &mut [u16]) -> usize {
    let m = a.tokens.len();
    let (score, cross) = tmp.split_at_mut(m + 1);
    score.fill(0);
    for x in (0..d.tokens.len()).rev() {
        let here = d.text(x);
        if x + 1 == mid {
            for (j, p) in cross[..=m].iter_mut().enumerate() {
                *p = j as u16;
            }
        }
        let mut diagonal = (0, cross[m]);
        for y in (0..m).rev() {
            let down = (score[y], cross[y]);
            if here == a.text(y) {
                score[y] = diagonal.0 + 1;
                cross[y] = diagonal.1;
            } else if down.0 < score[y + 1] {
                score[y] = score[y + 1];
                cross[y] = cross[y + 1];
            }
            diagonal = down;
        }
    }
    usize::from(cross[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(d: &str, a: &str) {
        let mut d_tmp = vec![Token::default(); d.len()];
        let mut a_tmp = vec![Token::default(); a.len()];
        let left = Words::new(d, &mut d_tmp);
        let right = Words::new(a, &mut a_tmp);
        let before = (left.tokens.len() + 1) * (right.tokens.len() + 1);
        let mut expected = (
            vec![false; d.chars().count()],
            vec![false; a.chars().count()],
        );
        let mut actual = expected.clone();
        // A full table serves as a reference for every subdivision.
        solve(
            left,
            right,
            &mut expected.0,
            &mut expected.1,
            &mut vec![0; before],
        );
        compare(d, a, &mut actual.0, &mut actual.1);
        assert_eq!(expected, actual, "{d:?} -> {a:?}");
    }

    #[test]
    fn midpoint_keeps_the_same_word_choices_on_ties() {
        let mut state = 42u32;
        let mut text = |n: usize| -> String {
            (0..n)
                .map(|_| {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    ['α', '+', ',', ' ', '+', ';', ':', 'a'][(state >> 29) as usize]
                })
                .collect()
        };
        for i in 0..32 {
            check(&text(15 + i * 7), &text(258 - 5 * i));
        }
        check(&"+".repeat(2000), "-");
        check("one", &"-".repeat(2000));
        check(&".,".repeat(129), &",.".repeat(132));
        check(&" λ".repeat(211), &"λ ".repeat(100));
        check(&". ".repeat(120), "");
        check("", &"+ ".repeat(120));
    }
}
