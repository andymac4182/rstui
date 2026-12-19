//! Borrow hot string fragments from a complete, framed record. In
//! particular, don't rebuild a map for every streamed token.
use super::{Error, Limits};
use serde::Deserialize;
use serde_json::{Value, value::RawValue};
use std::{
    borrow::Cow,
    collections::{HashSet, VecDeque},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Record<'a> {
    #[serde(rename = "type", borrow)]
    pub kind: Cow<'a, str>,
    #[serde(default, borrow)]
    pub event_id: Cow<'a, str>,
    #[serde(default, borrow)]
    pub thread_id: Cow<'a, str>,
    #[serde(default, borrow)]
    pub run_id: Cow<'a, str>,
    #[serde(default, borrow)]
    pub message_id: Cow<'a, str>,
    #[serde(default, borrow)]
    pub role: Cow<'a, str>,
    #[serde(default, borrow)]
    pub tool_call_id: Cow<'a, str>,
    #[serde(default, borrow)]
    pub tool_call_name: Cow<'a, str>,
    #[serde(default, borrow)]
    pub parent_message_id: Cow<'a, str>,
    #[serde(default, borrow)]
    pub delta: Option<&'a RawValue>,
}

impl Record<'_> {
    // serde has already checked the JSON structure and located the
    // exact byte range of the delta. Decode directly into the destination
    // instead of allocating a second string for every escaped fragment.
    pub fn append(&self, target: &mut String, max: usize) -> Result<(), Error> {
        let raw = self.delta.ok_or(Error::Malformed)?.get();
        let data = raw
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .ok_or(Error::Malformed)?;
        let old = target.len();
        decode(data, target, max).inspect_err(|_| target.truncate(old))
    }
}

fn code_unit(raw: &mut &str) -> Result<u16, Error> {
    let (digits, rest) = raw.split_at_checked(4).ok_or(Error::Malformed)?;
    let value = u16::from_str_radix(digits, 16).map_err(|_| Error::Malformed)?;
    *raw = rest;
    Ok(value)
}
fn unicode(raw: &mut &str) -> Result<char, Error> {
    let unit = code_unit(raw)?;
    if let Some(c) = char::from_u32(u32::from(unit)) {
        return Ok(c);
    }
    // A surrogate pair is exactly two consecutive UTF-16 escapes.
    *raw = raw.strip_prefix("\\u").ok_or(Error::Malformed)?;
    let low = code_unit(raw)?;
    char::decode_utf16([unit, low])
        .next()
        .and_then(Result::ok)
        .ok_or(Error::Malformed)
}

fn decode(mut raw: &str, target: &mut String, max: usize) -> Result<(), Error> {
    loop {
        let (segment, escape) = match raw.split_once('\\') {
            Some((text, rest)) => (text, Some(rest)),
            None => (raw, None),
        };
        if segment.len() > max.saturating_sub(target.len()) {
            return Err(Error::Limit);
        }
        target.push_str(segment);
        let Some(rest) = escape else {
            return Ok(());
        };
        let (tag, tail) = rest.split_at_checked(1).ok_or(Error::Malformed)?;
        raw = tail;
        let c = match tag {
            "\"" => '"',
            "\\" => '\\',
            "/" => '/',
            "b" => '\u{8}',
            "f" => '\u{c}',
            "n" => '\n',
            "r" => '\r',
            "t" => '\t',
            "u" => unicode(&mut raw)?,
            _ => return Err(Error::Malformed),
        };
        if c.len_utf8() > max.saturating_sub(target.len()) {
            return Err(Error::Limit);
        }
        target.push(c);
    }
}

pub(super) fn required<'a>(object: &'a Value, name: &str) -> Result<&'a str, Error> {
    object
        .get(name)
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
        .ok_or(Error::Malformed)
}

pub(super) fn body(bytes: &[u8]) -> Result<Value, Error> {
    serde_json::from_slice(bytes).map_err(|_| Error::Malformed)
}

// Retain a bounded, exact set of event ids across connections for one
// run. Recycle the oldest pair of strings instead of allocating at every
// token. Never use message id or delta contents as a replay identity.
#[derive(Default)]
pub(super) struct Replay {
    ids: HashSet<String>,
    order: VecDeque<String>,
}
impl Replay {
    pub fn clear(&mut self) {
        self.ids.clear();
        self.order.clear();
    }
    pub fn contains(&self, id: &str) -> bool {
        self.ids.contains(id)
    }
    pub fn last(&self) -> Option<&str> {
        self.order.back().map(String::as_str)
    }
    pub fn insert(&mut self, id: &str, limit: Limits) {
        if limit.replay == 0 {
            return;
        }
        // Keep the saturated table below half load. Continual deletion
        // and insertion can otherwise force a resize even when the
        // number of distinct ids never exceeds the configured window.
        if self.order.len() + 1 == limit.replay {
            self.ids.reserve(limit.replay.saturating_add(1));
        }
        let (mut key, mut copy) = if self.order.len() == limit.replay {
            let old = self.order.pop_front().expect("nonempty replay buffer");
            let key = self.ids.take(old.as_str()).expect("recorded id");
            (key, old)
        } else {
            (String::new(), String::new())
        };
        key.clear();
        key.push_str(id);
        copy.clear();
        copy.push_str(id);
        self.ids.insert(key);
        self.order.push_back(copy);
    }
}
