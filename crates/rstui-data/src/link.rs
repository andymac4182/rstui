//! Local, slash-separated application links with reusable parsing storage.
//!
//! A link names a screen inside an application. It cannot switch hosts or
//! open files. Match decoded segments first, then validate domain IDs and
//! search parameters in the same function used for command-line navigation.
//!
//! ```
//! use rstui_data::RouteLink;
//! let link: RouteLink = "/team/42/rooms?q=code%20review".parse().unwrap();
//! let Some(["team", id, "rooms"]) = link.path() else { panic!("unknown screen") };
//! assert_eq!(id.parse::<u64>(), Ok(42));
//! assert_eq!(link.get("q"), Some("code review"));
//! assert_eq!(link.to_string(), "/team/42/rooms?q=code%20review");
//! ```

use std::{
    fmt::{self, Write},
    ops::Range,
    str::FromStr,
};

/// Why a local link cannot be used.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum LinkError {
    /// Links start with one slash. Fragments and raw whitespace are invalid.
    Syntax,
    /// Invalid percent escape or decoded UTF-8.
    Encoding,
    /// A decoded component contains a control character.
    Control,
    /// An empty path segment, dot segment or embedded path separator.
    Segment,
    /// A parameter needs a name and an equals sign.
    Parameter,
    /// Each decoded parameter name may appear at most once.
    Duplicate,
}
impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Syntax => "expected an absolute local link without fragments or whitespace",
            Self::Encoding => "invalid percent escape or UTF-8",
            Self::Control => "control character in link",
            Self::Segment => "invalid path segment",
            Self::Parameter => "expected a named query parameter with a value",
            Self::Duplicate => "duplicate query parameter",
        })
    }
}
impl std::error::Error for LinkError {}

type Part = Range<usize>;

/// Decoded local route. The default is the root (`/`). Parsing borrows no
/// input and reuses scratch space across calls. Use `write!(buffer, "{link}")`
/// to format a stable, percent-encoded link into an existing string.
///
/// Spaces are encoded as `%20`. A plus is always a literal plus. Parameters
/// serialize in key order. Reject unknown names in the route's own decoder.
#[derive(Debug, Default, Clone)]
pub struct RouteLink {
    text: String,
    segments: Vec<Part>,
    params: Vec<(Part, Part)>,
    scratch: Vec<u8>,
}

fn nibble(c: u8) -> Result<u8, LinkError> {
    match c {
        b'0'..=b'9' => Ok(c - b'0'),
        b'a'..=b'f' => Ok(c - b'a' + 10),
        b'A'..=b'F' => Ok(c - b'A' + 10),
        _ => Err(LinkError::Encoding),
    }
}

impl RouteLink {
    fn reset(&mut self) {
        self.text.clear();
        self.segments.clear();
        self.params.clear();
        self.scratch.clear();
    }
    fn append(&mut self, input: &str, escaped: bool) -> Result<Part, LinkError> {
        let start = self.text.len();
        let value = if escaped && input.contains('%') {
            self.scratch.clear();
            let mut bytes = input.bytes();
            while let Some(b) = bytes.next() {
                let b = if b == b'%' {
                    let high = nibble(bytes.next().ok_or(LinkError::Encoding)?)?;
                    let low = nibble(bytes.next().ok_or(LinkError::Encoding)?)?;
                    high * 16 + low
                } else {
                    b
                };
                self.scratch.push(b);
            }
            std::str::from_utf8(&self.scratch).map_err(|_| LinkError::Encoding)?
        } else {
            input
        };
        if value.chars().any(char::is_control) {
            return Err(LinkError::Control);
        }
        self.text.push_str(value);
        Ok(start..self.text.len())
    }

    fn fill<'a>(
        &mut self,
        path: impl IntoIterator<Item = &'a str>,
        params: impl IntoIterator<Item = Result<(&'a str, &'a str), LinkError>>,
        escaped: bool,
    ) -> Result<(), LinkError> {
        for segment in path {
            let part = self.append(segment, escaped)?;
            let name = &self.text[part.clone()];
            if matches!(name, "" | "." | "..") || name.contains(['/', '\\']) {
                return Err(LinkError::Segment);
            }
            self.segments.push(part);
        }
        for pair in params {
            let (name, value) = pair?;
            if name.is_empty() {
                return Err(LinkError::Parameter);
            }
            let key = self.append(name, escaped)?;
            let value = self.append(value, escaped)?;
            self.params.push((key, value));
        }
        let text = &self.text;
        self.params
            .sort_unstable_by(|(a, _), (b, _)| text[a.clone()].cmp(&text[b.clone()]));
        if self
            .params
            .windows(2)
            .any(|p| text[p[0].0.clone()] == text[p[1].0.clone()])
        {
            return Err(LinkError::Duplicate);
        }
        Ok(())
    }

    /// Parse into existing storage. A failed parse resets the link to root.
    pub fn parse_into(&mut self, input: &str) -> Result<(), LinkError> {
        self.reset();
        let raw = input.strip_prefix('/').ok_or(LinkError::Syntax)?;
        if raw.contains('#') || raw.chars().any(char::is_whitespace) {
            return Err(LinkError::Syntax);
        }
        let (path, query) = raw
            .split_once('?')
            .map_or((raw, None), |(p, q)| (p, Some(q)));
        let segments = (!path.is_empty())
            .then_some(path)
            .into_iter()
            .flat_map(|s| s.split('/'));
        let params = query
            .into_iter()
            .flat_map(|s| s.split('&'))
            .map(|pair| pair.split_once('=').ok_or(LinkError::Parameter));
        let result = self.fill(segments, params, true);
        if result.is_err() {
            self.reset();
        }
        result
    }

    /// Build a link from decoded values, e.g. `set(["rooms", "A B"], [("q", "C++")])`.
    /// Invalid values reset the link to root.
    pub fn set<'a>(
        &mut self,
        segments: impl IntoIterator<Item = &'a str>,
        params: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<(), LinkError> {
        self.reset();
        let result = self.fill(segments, params.into_iter().map(Ok), false);
        if result.is_err() {
            self.reset();
        }
        result
    }
    /// Match the complete path with a fixed-size Rust array pattern.
    #[must_use]
    pub fn path<const N: usize>(&self) -> Option<[&str; N]> {
        (self.segments.len() == N)
            .then(|| std::array::from_fn(|i| &self.text[self.segments[i].clone()]))
    }
    /// Walk decoded path segments in order. The root has no segments.
    pub fn segments(&self) -> impl DoubleEndedIterator<Item = &str> + ExactSizeIterator {
        self.segments.iter().map(|part| &self.text[part.clone()])
    }
    /// Iterate decoded parameters by name, including empty values.
    pub fn params(&self) -> impl DoubleEndedIterator<Item = (&str, &str)> + ExactSizeIterator {
        self.params
            .iter()
            .map(|(k, v)| (&self.text[k.clone()], &self.text[v.clone()]))
    }
    /// Look up a decoded parameter by name.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        let i = self
            .params
            .binary_search_by(|(k, _)| self.text[k.clone()].cmp(key))
            .ok()?;
        Some(&self.text[self.params[i].1.clone()])
    }
    /// Parse a typed parameter. Missing and invalid values remain distinct.
    pub fn parameter<T: FromStr>(&self, key: &str) -> Result<Option<T>, T::Err> {
        self.get(key).map(str::parse).transpose()
    }
}

impl FromStr for RouteLink {
    type Err = LinkError;
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut link = Self::default();
        link.parse_into(text)?;
        Ok(link)
    }
}
fn encode(f: &mut fmt::Formatter<'_>, s: &str) -> fmt::Result {
    const HEX: &[u8] = b"0123456789ABCDEF";
    let mut start = 0;
    for (i, b) in s.bytes().enumerate() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            continue;
        }
        // Escaped bytes can be inside a UTF-8 scalar. Only slice the
        // nonempty ASCII runs between them.
        if start < i {
            f.write_str(&s[start..i])?;
        }
        f.write_char('%')?;
        f.write_char(HEX[(b >> 4) as usize] as char)?;
        f.write_char(HEX[(b & 15) as usize] as char)?;
        start = i + 1;
    }
    f.write_str(&s[start..])
}
impl fmt::Display for RouteLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_char('/')?;
        for (i, segment) in self.segments().enumerate() {
            if i > 0 {
                f.write_char('/')?;
            }
            encode(f, segment)?;
        }
        for (i, (key, value)) in self.params().enumerate() {
            f.write_char(if i == 0 { '?' } else { '&' })?;
            encode(f, key)?;
            f.write_char('=')?;
            encode(f, value)?;
        }
        Ok(())
    }
}
