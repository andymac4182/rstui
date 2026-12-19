//! A bounded stream of diagnostic metadata. Filters are applied during
//! updates so scrolling costs the same with a hundred or a million events.

use super::{InspectorFields, InspectorPanel, InspectorRow, SourceLocation};
use rstui_core::Style;
use std::{collections::VecDeque, time::Duration};

use rstui_widgets::{LogLevel, LogPalette};
/// Static labels and numeric measurements for one event. Supply stable
/// names such as `"cache"` and `"miss"`. The log never copies request or
/// message bodies, stack traces or values from the UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// LogLevel used by the filter.
    pub severity: LogLevel,
    /// Component or subsystem name.
    pub target: &'static str,
    /// Name of the operation.
    pub name: &'static str,
    /// Optional local ID for following a request or batch between events.
    pub correlation: Option<u64>,
    /// Optional clock reading relative to the start of the session.
    pub elapsed: Option<Duration>,
    /// Optional measured operation time.
    pub duration: Option<Duration>,
    /// Optional source location supplied by the application.
    pub source: Option<SourceLocation>,
}

impl Diagnostic {
    /// Construct a diagnostic without any optional fields.
    #[must_use]
    pub const fn new(severity: LogLevel, target: &'static str, name: &'static str) -> Self {
        Self {
            severity,
            target,
            name,
            correlation: None,
            elapsed: None,
            duration: None,
            source: None,
        }
    }
    /// Record the caller's source coordinates, with no backtrace.
    #[track_caller]
    #[must_use]
    pub fn here(mut self) -> Self {
        self.source = Some(SourceLocation::here());
        self
    }
}

/// Sequence numbers are monotonic even across clear and ring wraparound.
/// The filtered index has the same capacity as the ring.
#[derive(Debug)]
pub struct EventLog {
    events: VecDeque<Diagnostic>,
    visible: VecDeque<u64>,
    search: String,
    minimum: LogLevel,
    capacity: usize,
    sequence: u64,
    paused: bool,
}

impl EventLog {
    /// Reserve the ring and match index. A zero-sized log ignores events.
    /// The first 128 filter bytes need no additional storage.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            events: VecDeque::with_capacity(capacity),
            visible: VecDeque::with_capacity(capacity),
            search: String::with_capacity(128),
            minimum: LogLevel::Trace,
            capacity,
            sequence: 0,
            paused: false,
        }
    }
    /// Record an event, evicting the oldest when full. Returns the new
    /// sequence number or `None` while paused, disabled or out of IDs.
    pub fn record(&mut self, event: Diagnostic) -> Option<u64> {
        if self.paused || self.capacity == 0 {
            return None;
        }
        let next = self.sequence.checked_add(1)?;
        if self.events.len() == self.capacity {
            if self.visible.front() == Some(&self.first()) {
                self.visible.pop_front();
            }
            self.events.pop_front();
        }
        self.sequence = next;
        self.events.push_back(event);
        if self.matches(&event) {
            self.visible.push_back(next);
        }
        Some(next)
    }
    /// Suspend or resume recording. Browsing and filtering remain available.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }
    /// Whether recording has been suspended explicitly.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.paused
    }
    /// Drop retained entries and keep filter, recording state and capacity.
    pub fn clear(&mut self) {
        self.visible.clear();
        self.events.clear();
    }
    /// Number of retained entries before filtering.
    #[must_use]
    pub fn retained(&self) -> usize {
        self.events.len()
    }

    fn first(&self) -> u64 {
        self.sequence - self.events.len() as u64 + 1
    }
    /// Retrieve a retained event by ID, independent of the active filter.
    #[must_use]
    pub fn event(&self, key: u64) -> Option<&Diagnostic> {
        if self.events.is_empty() {
            return None;
        }
        self.events
            .get(usize::try_from(key.checked_sub(self.first())?).ok()?)
    }

    /// Match ASCII case-insensitively against category or name. A non-ASCII
    /// filter matches the same UTF-8 sequence. Rebuild only on changes.
    pub fn set_filter(&mut self, minimum: LogLevel, search: &str) {
        if self.minimum == minimum && self.search == search {
            return;
        }
        self.minimum = minimum;
        self.search.clear();
        self.search.push_str(search);
        self.visible.clear();
        if !self.events.is_empty() {
            let start = self.first();
            for (i, e) in self.events.iter().enumerate() {
                if self.matches(e) {
                    self.visible.push_back(start + i as u64);
                }
            }
        }
    }
    /// Active minimum severity and text.
    #[must_use]
    pub fn filter(&self) -> (LogLevel, &str) {
        (self.minimum, &self.search)
    }

    fn matches(&self, e: &Diagnostic) -> bool {
        let needle = self.search.as_bytes();
        let includes = |s: &str| {
            s.as_bytes()
                .windows(needle.len())
                .any(|w| w.eq_ignore_ascii_case(needle))
        };
        e.severity >= self.minimum && (needle.is_empty() || includes(e.target) || includes(e.name))
    }
}

impl InspectorPanel for EventLog {
    fn title(&self) -> &str {
        "Events"
    }
    fn follow_tail(&self) -> bool {
        true
    }
    fn len(&self) -> usize {
        self.visible.len()
    }
    fn key(&self, index: usize) -> u64 {
        self.visible[index]
    }
    fn locate(&self, key: u64) -> Option<usize> {
        self.visible.binary_search(&key).ok()
    }
    fn source(&self, index: usize) -> Option<SourceLocation> {
        self.event(*self.visible.get(index)?)?.source
    }
    fn row(&self, index: usize, row: &mut InspectorRow<'_>) {
        let Some(&id) = self.visible.get(index) else {
            return;
        };
        let Some(e) = self.event(id) else {
            return;
        };
        let style = Style::new().fg(LogPalette::default().color(e.severity));
        row.styled(style, e.severity.tag());
        row.write(format_args!("  {}  {}", e.target, e.name));
        if let Some(key) = e.correlation {
            row.write(format_args!("  #{key}"));
        }
        if let Some(d) = e.duration {
            row.write(format_args!("  {} µs", d.as_micros()));
        }
    }
    fn details(&self, index: usize, fields: &mut InspectorFields<'_>) {
        let Some(&id) = self.visible.get(index) else {
            return;
        };
        let Some(e) = self.event(id) else {
            return;
        };
        fields.field("Event", id);
        fields.field("Level", e.severity.tag());
        fields.field("Target", e.target);
        fields.field("Name", e.name);
        if let Some(key) = e.correlation {
            fields.field("Related", key);
        }
        if let Some(t) = e.elapsed {
            fields.field("Elapsed", format_args!("{} ms", t.as_millis()));
        }
        if let Some(t) = e.duration {
            fields.field("Duration", format_args!("{} µs", t.as_micros()));
        }
    }
}
