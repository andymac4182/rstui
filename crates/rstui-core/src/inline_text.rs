//! Short formatted labels for immediate-mode rendering.

use std::fmt::{self, Write};

/// UTF-8 scratch space for a single label. Keeps up to `N` bytes inline (128 by default),
/// spilling to a string for longer labels without truncating the text.
/// Use [`crate::format_inline!`] to construct one from formatting arguments.
#[derive(Debug, Clone)]
pub struct InlineText<const N: usize = 128> {
    bytes: [u8; N],
    len: usize,
    overflow: Option<String>,
}

impl<const N: usize> Default for InlineText<N> {
    fn default() -> Self {
        Self {
            bytes: [0; N],
            len: 0,
            overflow: None,
        }
    }
}

impl<const N: usize> InlineText<N> {
    /// Discard the text and keep any spill capacity for the next write.
    pub fn clear(&mut self) {
        self.len = 0;
        if let Some(s) = &mut self.overflow {
            s.clear();
        }
    }

    /// Current length in bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.overflow.as_ref().map_or(self.len, String::len)
    }

    /// Whether no text has been written since construction or clearing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Number of UTF-8 bytes that fit without growing storage.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.overflow.as_ref().map_or(N, String::capacity)
    }

    /// Formats a label. The inline path needs no allocator.
    #[must_use]
    pub fn new(args: fmt::Arguments<'_>) -> Self {
        let mut text = Self::default();
        text.write_fmt(args).expect("formatting a label failed");
        text
    }

    /// Borrows the complete label.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.overflow.as_deref().unwrap_or_else(|| {
            // Only complete &str fragments are copied into this prefix.
            std::str::from_utf8(&self.bytes[..self.len]).expect("valid UTF-8")
        })
    }
}

impl<const N: usize> From<&str> for InlineText<N> {
    fn from(text: &str) -> Self {
        Self::new(format_args!("{text}"))
    }
}

impl<const N: usize> From<String> for InlineText<N> {
    fn from(text: String) -> Self {
        if text.len() <= N {
            Self::from(text.as_str())
        } else {
            // Keep ownership of the existing allocation, even when the
            // caller passes a large, already formatted notification.
            Self {
                bytes: [0; N],
                len: 0,
                overflow: Some(text),
            }
        }
    }
}

impl<const N: usize> Write for InlineText<N> {
    fn write_str(&mut self, part: &str) -> fmt::Result {
        if let Some(s) = &mut self.overflow {
            s.push_str(part);
        } else if part.len() <= self.bytes.len() - self.len {
            self.bytes[self.len..self.len + part.len()].copy_from_slice(part.as_bytes());
            self.len += part.len();
        } else {
            let mut s = String::with_capacity(self.len + part.len());
            s.push_str(self.as_str());
            s.push_str(part);
            self.overflow = Some(s);
        }
        Ok(())
    }
}

impl<const N: usize> AsRef<str> for InlineText<N> {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl<const N: usize> std::ops::Deref for InlineText<N> {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}

// A cleared, reused label may still own a heap buffer while a new
// label with exactly the same contents fits inline.
impl<const N: usize> PartialEq for InlineText<N> {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl<const N: usize> Eq for InlineText<N> {}

impl<const N: usize> PartialEq<&str> for InlineText<N> {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl<const N: usize> fmt::Display for InlineText<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

/// Like [`format!`], with stack storage for short labels.
///
/// ```
/// let page = 4;
/// let label = rstui_core::format_inline!("Page {page:02}");
/// assert_eq!(&*label, "Page 04");
/// ```
#[macro_export]
macro_rules! format_inline {
    ($($arg:tt)*) => { $crate::InlineText::<128>::new(format_args!($($arg)*)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equality_compares_text_across_storage_modes() {
        let mut reused = InlineText::<4>::from("a long message");
        reused.clear();
        reused.write_str("now").unwrap();
        assert_eq!(reused, InlineText::from("now"));
        assert_ne!(reused, InlineText::from("then"));
    }

    #[test]
    fn converting_owned_text_reuses_large_strings_and_inlines_short_ones() {
        let label = InlineText::<4>::from("λ".to_owned());
        assert!(label.overflow.is_none());
        assert_eq!(label.as_str(), "λ");
        let long = "🚀→".to_owned();
        let storage = long.as_ptr();
        let mut text = InlineText::<4>::from(long);
        assert_eq!(text.as_ptr(), storage);
        write!(text, " ready").unwrap();
        assert_eq!(text.as_str(), "🚀→ ready");
        assert_eq!(InlineText::<0>::from("a").as_str(), "a");
    }

    #[test]
    fn clearing_reuses_inline_and_spilled_storage() {
        let mut label = InlineText::<4>::default();
        assert_eq!(label.capacity(), 4);
        write!(label, "ab").unwrap();
        label.clear();
        write!(label, "βγ").unwrap();
        assert_eq!(label.as_str(), "βγ");
        write!(label, "d").unwrap();
        let (base, n) = (label.as_ptr(), label.capacity());
        label.clear();
        assert!(label.is_empty());
        write!(label, "again").unwrap();
        assert_eq!((label.as_ptr(), label.capacity()), (base, n));
        assert_eq!(label.as_str(), "again");
    }

    #[test]
    fn spills_only_after_capacity_and_keeps_unicode() {
        let mut label = format_inline!("{}", "é".repeat(64));
        assert!(label.overflow.is_none());
        write!(label, "🦀").unwrap();
        write!(label, " tail").unwrap();
        assert_eq!(label.as_str(), format!("{}🦀 tail", "é".repeat(64)));
    }
}
