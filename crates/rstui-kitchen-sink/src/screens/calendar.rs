//! A flagship **Calendar** experience: a real scheduling app composed from the
//! whole `rstui_widgets` calendar family. A [`DateNavigator`] toolbar on the
//! top row drives a Day / Week / Month / Year / Agenda body
//! ([`DayView`]/[`WeekView`]/[`MonthView`]/[`YearView`]/[`AgendaView`]); an
//! event opens an [`EventCard`] detail modal; `n` / `e` open the
//! [`EventEditor`] dialog with real [`Input`]/[`Switch`]/[`TimePicker`]/
//! [`DatePicker`]/[`Select`]/[`Editor`](rstui_code::Editor) controls wired to a
//! caller-owned model.
//!
//! **Keyboard** — no modal: `d/w/m/y/a` switch view, `←/→` (or `[`/`]`) page
//! the period, `t` jumps to today, `↑/↓` move the selection through the
//! period's events (or the day ±7 in Month), `n` creates / `e` edits an event,
//! `Enter` opens the selected event's detail, `x`/`Delete` deletes it. The
//! detail modal: `Esc`/`Enter` close, `e` edit, `x` delete. The editor modal:
//! `Tab`/`↑↓` move the [`FocusRing`], type into the focused text field,
//! `Space` toggles all-day / cycles the calendar, `←/→` nudge the focused time
//! / date / category, `Enter` on Save commits, `Esc` cancels.
//!
//! **Mouse** — the board drag seam: pressing an event in the active view
//! claims the gesture ([`on_press`](State::on_press) → drag ghost →
//! [`on_release`](State::on_release) maps the drop back to a day/slot and
//! reschedules the event, preserving its duration). A plain click on the
//! toolbar hits a [`NavTarget`]; a click on an event opens its detail; a click
//! on empty grid selects the day (Week/Day: seeds a new event there).
//!
//! Everything is **deterministic**: a fixed seed of ~12 May-2026 events, a
//! fixed "now" of 11:30 and "today" of the 14th, no wall clock and no RNG, so
//! the kitchen-sink Harness tests stay reproducible. The widgets do no date
//! math; this screen only does day-of-month arithmetic against a static
//! month/weekday name table.

use rstui_code::Editor;
use rstui_core::format_inline;
use rstui_core::{
    Constraint, FocusId, FocusRing, InlineText, KeyCode, Layout, Line, Position, Rect, Style,
    TextArea, TextEdit, stylize::Stylize,
};
use rstui_runtime::Frame;
use rstui_widgets::{
    AgendaView, Block, BorderType, CalendarEvent, DateNavigator, DatePicker, DayView, EventCard,
    EventEditor, EventEditorField, Input, MonthView, NavTarget, Paragraph, Select, Switch,
    TimePicker, ToastLevel, WeekView, Wrap, YearView,
    event::{MINUTES_PER_DAY, time_label},
};

use crate::screens::ScreenOutcome;
use crate::theme::Theme;

/// Static month names (1-indexed via `- 1`). The screen — not the widgets —
/// may build period labels from a table; this is the only "date math".
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Static weekday names, `0 = Sunday … 6 = Saturday` (the C `tm_wday` order the
/// calendar widgets use). The 1st of May 2026 is a Friday (index 5).
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// The Week header's per-column day labels.
const WEEK_DAY_LABELS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// The four event categories, their fixed colour drawn from the theme.
const CATEGORIES: [&str; 4] = ["Work", "Personal", "Health", "Travel"];

/// Days in the modelled month (May 2026 has 31).
const DAY_COUNT: u32 = 31;

/// Weekday index of day-of-month 1 (May 1 2026 is a Friday).
const WEEKDAY_OF_FIRST: u32 = 5;

/// 2026's `(day_count, weekday_of_first)` per month, January…December
/// (`0` = Sunday). Caller-owned date facts the screen hands `YearView` so it
/// can draw all twelve mini-months — the widget itself does **no** date math
/// (without these it correctly renders blank). May is `(31, 5)`, consistent
/// with [`DAY_COUNT`]/[`WEEKDAY_OF_FIRST`].
const MONTHS_2026: [(u32, u32); 12] = [
    (31, 4), // Jan — Thu
    (28, 0), // Feb — Sun
    (31, 0), // Mar — Sun
    (30, 3), // Apr — Wed
    (31, 5), // May — Fri
    (30, 1), // Jun — Mon
    (31, 3), // Jul — Wed
    (31, 6), // Aug — Sat
    (30, 2), // Sep — Tue
    (31, 4), // Oct — Thu
    (30, 0), // Nov — Sun
    (31, 2), // Dec — Tue
];

/// The fixed "today" day-of-month (deterministic — no wall clock).
const TODAY: u32 = 14;

/// The fixed "now" minute-of-day for the now-line (11:30, deterministic).
const NOW_MIN: u16 = 11 * 60 + 30;

/// View-mode indices — these match [`DateNavigator`]'s default segment order
/// (`Day/Week/Month/Year/Agenda`).
const DAY: usize = 0;
const WEEK: usize = 1;
const MONTH: usize = 2;
const YEAR: usize = 3;
const AGENDA: usize = 4;

/// Editor focus-ring ids, in tab order. Time ids are skipped while all-day.
const F_TITLE: FocusId = FocusId::new(0);
const F_ALLDAY: FocusId = FocusId::new(1);
const F_START_DATE: FocusId = FocusId::new(2);
const F_START_TIME: FocusId = FocusId::new(3);
const F_END_DATE: FocusId = FocusId::new(4);
const F_END_TIME: FocusId = FocusId::new(5);
const F_LOCATION: FocusId = FocusId::new(6);
const F_CALENDAR: FocusId = FocusId::new(7);
const F_DESC: FocusId = FocusId::new(8);
const F_SAVE: FocusId = FocusId::new(9);
const F_CANCEL: FocusId = FocusId::new(10);

/// The full editor ring order (also the click hit-test order).
const EDITOR_ORDER: [FocusId; 11] = [
    F_TITLE,
    F_ALLDAY,
    F_START_DATE,
    F_START_TIME,
    F_END_DATE,
    F_END_TIME,
    F_LOCATION,
    F_CALENDAR,
    F_DESC,
    F_SAVE,
    F_CANCEL,
];

/// The category accent colour, resolved from the live theme.
fn category_color(theme: &Theme, cat: usize) -> rstui_core::Color {
    match cat {
        0 => theme.accent,     // Work
        1 => theme.accent_alt, // Personal
        2 => theme.ok,         // Health
        _ => theme.warn,       // Travel
    }
}

/// Seed or editor input. Move its strings directly into the event model.
struct Ev {
    id: u64,
    title: std::borrow::Cow<'static, str>,
    day: u32,
    end_day: u32,
    start_min: u16,
    end_min: u16,
    all_day: bool,
    cat: usize,
    location: std::borrow::Cow<'static, str>,
    description: std::borrow::Cow<'static, str>,
}

impl Ev {
    fn into_event(self, colors: &[rstui_core::Color; 4]) -> (CalendarEvent<'static>, usize) {
        let event = CalendarEvent::new(self.id, self.title)
            .with_day(i64::from(self.day))
            .with_end_day(i64::from(self.end_day))
            .with_all_day(self.all_day)
            .with_span(self.start_min, self.end_min)
            .with_color(colors[self.cat])
            .with_location(self.location)
            .with_description(self.description);
        (event, self.cat)
    }
}

/// The open modal, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Modal {
    /// Nothing open — the calendar body has the keyboard.
    None,
    /// The [`EventCard`] detail for this event id.
    Detail(u64),
    /// The [`EventEditor`] dialog (create or edit).
    Editor,
}

/// The editor dialog's caller-owned model (the widget owns no state).
#[derive(Debug)]
struct EditorState {
    /// `None` ⇒ creating a new event; `Some(id)` ⇒ editing that event.
    edit_id: Option<u64>,
    title: TextEdit,
    all_day: bool,
    start_day: u32,
    end_day: u32,
    start_min: u16,
    end_min: u16,
    location: TextEdit,
    category: usize,
    description: TextArea,
    focus: FocusRing,
}

impl EditorState {
    /// A blank editor seeded to `day`, 09:00–10:00, Work, focus on the title.
    fn new(day: u32) -> Self {
        Self {
            edit_id: None,
            title: TextEdit::new(),
            all_day: false,
            start_day: day,
            end_day: day,
            start_min: 9 * 60,
            end_min: 10 * 60,
            location: TextEdit::new(),
            category: 0,
            description: TextArea::new(),
            focus: FocusRing::with_ids(EDITOR_ORDER),
        }
    }

    /// An editor prefilled from an existing model event.
    fn from_event(ev: &CalendarEvent<'_>, category: usize) -> Self {
        let mut s = Self::new(ev.day() as u32);
        s.edit_id = Some(ev.id());
        s.title = TextEdit::from_value(ev.title());
        s.all_day = ev.all_day();
        s.start_day = ev.day() as u32;
        s.end_day = ev.end_day() as u32;
        s.start_min = ev.start_min();
        s.end_min = ev.end_min();
        s.location = TextEdit::from_value(ev.location());
        s.category = category;
        s.description = TextArea::from_value(ev.description());
        s
    }

    /// The focused single-line field, when focus is on one.
    fn focused_text(&mut self) -> Option<&mut TextEdit> {
        match self.focus.focused()? {
            id if id == F_TITLE => Some(&mut self.title),
            id if id == F_LOCATION => Some(&mut self.location),
            _ => None,
        }
    }

    /// Advance the ring, skipping the two time fields while all-day (their
    /// rects are zero, so they must not be focusable either).
    fn focus_step(&mut self, forward: bool) {
        for _ in 0..EDITOR_ORDER.len() {
            if forward {
                self.focus.focus_next();
            } else {
                self.focus.focus_prev();
            }
            let f = self.focus.focused();
            if self.all_day && (f == Some(F_START_TIME) || f == Some(F_END_TIME)) {
                continue;
            }
            break;
        }
    }
}

/// An in-flight event drag: the event id and the live pointer position (the
/// Kanban-board drag seam, reused).
#[derive(Debug, Clone, Copy)]
struct Drag {
    id: u64,
    origin: Position,
    at: Position,
    moved: bool,
    // Keep the particular day and quarter-hour the user picked up
    // under the pointer, even when the appointment spans several slots.
    days: i64,
    minutes: u16,
}

struct DropTarget {
    day: u32,
    minute: Option<u16>,
    rect: Rect,
}

/// The calendar's caller-owned state — a plain model the pure `view` reads.
#[derive(Debug)]
pub(crate) struct State {
    events: Vec<CalendarEvent<'static>>,
    // Event colours are presentation data. Keep the corresponding
    // category index so a palette change only patches the colour.
    categories: Vec<usize>,
    colors: [rstui_core::Color; 4],
    next_id: u64,
    view_mode: usize,
    selected_day: u32,
    selected_event: Option<u64>,
    agenda_off: usize,
    modal: Modal,
    editor: EditorState,
    drag: Option<Drag>,
}

impl State {
    /// A seeded calendar: ~12 events across May 2026, the 14th selected.
    pub(crate) fn new() -> Self {
        let seed = [
            Ev {
                id: 1,
                title: "Team standup".into(),
                day: 14,
                end_day: 14,
                start_min: 9 * 60,
                end_min: 9 * 60 + 30,
                all_day: false,
                cat: 0,
                location: "Zoom".into(),
                description: "Daily sync — blockers & plan for the day.".into(),
            },
            Ev {
                id: 2,
                title: "Design review".into(),
                day: 14,
                end_day: 14,
                start_min: 9 * 60 + 15,
                end_min: 10 * 60 + 30,
                all_day: false,
                cat: 0,
                location: "Room 4".into(),
                description: "Overlaps standup — shows pack_day tiling.".into(),
            },
            Ev {
                id: 3,
                title: "1:1 with Sam".into(),
                day: 14,
                end_day: 14,
                start_min: 13 * 60,
                end_min: 13 * 60 + 45,
                all_day: false,
                cat: 1,
                location: "Cafe".into(),
                description: "Career & growth check-in.".into(),
            },
            Ev {
                id: 4,
                title: "Gym".into(),
                day: 14,
                end_day: 14,
                start_min: 18 * 60,
                end_min: 19 * 60,
                all_day: false,
                cat: 2,
                location: "Downtown gym".into(),
                description: "Leg day.".into(),
            },
            Ev {
                id: 5,
                title: "Conference".into(),
                day: 19,
                end_day: 21,
                start_min: 0,
                end_min: 0,
                all_day: true,
                cat: 3,
                location: "Convention Centre".into(),
                description: "Three-day multi-day all-day event.".into(),
            },
            Ev {
                id: 6,
                title: "Public holiday".into(),
                day: 4,
                end_day: 4,
                start_min: 0,
                end_min: 0,
                all_day: true,
                cat: 1,
                location: "".into(),
                description: "Office closed.".into(),
            },
            Ev {
                id: 7,
                title: "Sprint planning".into(),
                day: 11,
                end_day: 11,
                start_min: 10 * 60,
                end_min: 11 * 60 + 30,
                all_day: false,
                cat: 0,
                location: "Room 2".into(),
                description: "Plan the next sprint.".into(),
            },
            Ev {
                id: 8,
                title: "Dentist".into(),
                day: 7,
                end_day: 7,
                start_min: 8 * 60 + 30,
                end_min: 9 * 60 + 15,
                all_day: false,
                cat: 2,
                location: "Dental clinic".into(),
                description: "Routine check-up.".into(),
            },
            Ev {
                id: 9,
                title: "Flight to NYC".into(),
                day: 18,
                end_day: 18,
                start_min: 6 * 60 + 45,
                end_min: 10 * 60,
                all_day: false,
                cat: 3,
                location: "Gate B12".into(),
                description: "Travel for the conference.".into(),
            },
            Ev {
                id: 10,
                title: "Lunch with Alex".into(),
                day: 14,
                end_day: 14,
                start_min: 12 * 60,
                end_min: 13 * 60,
                all_day: false,
                cat: 1,
                location: "Bistro".into(),
                description: "Catch-up over lunch.".into(),
            },
            Ev {
                id: 11,
                title: "Quarterly review".into(),
                day: 28,
                end_day: 28,
                start_min: 14 * 60,
                end_min: 15 * 60 + 30,
                all_day: false,
                cat: 0,
                location: "Boardroom".into(),
                description: "Q2 numbers & roadmap.".into(),
            },
            Ev {
                id: 12,
                title: "Yoga class".into(),
                day: 22,
                end_day: 22,
                start_min: 7 * 60,
                end_min: 8 * 60,
                all_day: false,
                cat: 2,
                location: "Studio".into(),
                description: "Morning flow.".into(),
            },
        ];
        let dark = Theme::new(crate::theme::Mode::Dark);
        let colors = std::array::from_fn(|cat| category_color(&dark, cat));
        let (events, categories) = seed.into_iter().map(|e| e.into_event(&colors)).unzip();
        Self {
            events,
            categories,
            colors,
            next_id: 13,
            view_mode: MONTH,
            selected_day: TODAY,
            selected_event: Some(1),
            agenda_off: 0,
            modal: Modal::None,
            editor: EditorState::new(TODAY),
            drag: None,
        }
    }

    pub(crate) fn set_theme(&mut self, theme: &Theme) {
        self.colors = std::array::from_fn(|cat| category_color(theme, cat));
        for (event, &cat) in self.events.iter_mut().zip(&self.categories) {
            event.set_color(self.colors[cat]);
        }
    }

    // --- model helpers ----------------------------------------------------

    /// The model index of `id`, if present.
    fn index_of(&self, id: u64) -> Option<usize> {
        self.events.iter().position(|e| e.id() == id)
    }

    /// The inclusive `[lo, hi]` day-of-month window of the week containing
    /// `selected_day` (weeks start Sunday; clamped to the month).
    fn week_window(&self) -> (u32, u32) {
        // Weekday of `selected_day`: (WEEKDAY_OF_FIRST + (dom - 1)) % 7.
        let wd = (WEEKDAY_OF_FIRST + (self.selected_day - 1)) % 7;
        let lo = self.selected_day.saturating_sub(wd).max(1);
        let hi = (lo + 6).min(DAY_COUNT);
        (lo, hi)
    }

    /// Move the selection to the previous / next event in the active period.
    fn cycle_event(&mut self, forward: bool) {
        let (lo, hi) = match self.view_mode {
            DAY => (self.selected_day, self.selected_day),
            WEEK => self.week_window(),
            _ => (1, DAY_COUNT),
        };
        let key =
            |e: &CalendarEvent<'_>| (e.day(), if e.all_day() { 0 } else { e.start_min() }, e.id());
        let visible = || {
            self.events
                .iter()
                .filter(|e| e.day() <= i64::from(hi) && e.end_day() >= i64::from(lo))
        };
        let current = self
            .selected_event
            .and_then(|id| visible().find(|e| e.id() == id))
            .map(key);
        // Find the next chronological neighbour and the wrap target
        // without collecting or sorting the model on every arrow key.
        let next = match current {
            None => visible().min_by_key(|e| key(e)),
            Some(k) if forward => visible().min_by_key(|e| (key(e) <= k, key(e))),
            Some(k) => visible().max_by_key(|e| (key(e) < k, key(e))),
        };
        self.selected_event = next.map(|e| e.id());
        if let Some(e) = next {
            self.selected_day = e.day() as u32;
        }
    }

    /// Delete the selected event (if any); returns its title for the toast.
    fn delete_selected(&mut self) -> Option<String> {
        let id = self.selected_event?;
        let i = self.index_of(id)?;
        let title = self.events.remove(i).title().to_owned();
        self.categories.remove(i);
        self.selected_event = None;
        Some(title)
    }

    /// Commit the editor: write a new event or replace the edited one.
    fn commit_editor(&mut self) -> String {
        let ed = &self.editor;
        let title = if ed.title.value().trim().is_empty() {
            "(untitled)".to_string()
        } else {
            ed.title.value().to_string()
        };
        let start_day = ed.start_day.clamp(1, DAY_COUNT);
        let end_day = ed.end_day.clamp(start_day, DAY_COUNT);
        let (start_min, end_min) = if ed.all_day {
            (0, 0)
        } else {
            let s = ed.start_min.min(MINUTES_PER_DAY);
            (s, ed.end_min.min(MINUTES_PER_DAY).max(s))
        };
        let row = Ev {
            id: ed.edit_id.unwrap_or(self.next_id),
            title: title.clone().into(),
            day: start_day,
            end_day,
            start_min,
            end_min,
            all_day: ed.all_day,
            cat: ed.category.min(CATEGORIES.len() - 1),
            location: ed.location.value().to_owned().into(),
            description: ed.description.lines().join("\n").into(),
        };
        let (row, category) = row.into_event(&self.colors);
        match ed.edit_id.and_then(|id| self.index_of(id)) {
            Some(i) => {
                self.events[i] = row;
                self.categories[i] = category;
            }
            None => {
                self.events.push(row);
                self.categories.push(category);
                self.selected_event = Some(self.next_id);
                self.next_id += 1;
            }
        }
        if let Some(id) = self.editor.edit_id {
            self.selected_event = Some(id);
        }
        self.selected_day = start_day;
        title
    }

    // --- keyboard ---------------------------------------------------------

    pub(crate) fn editing(&self) -> bool {
        self.modal == Modal::Editor
    }

    /// Route a key. The screen is text-entry, so it receives every key; it
    /// consumes the ones it acts on.
    pub(crate) fn on_key(&mut self, code: KeyCode) -> ScreenOutcome {
        match self.modal {
            Modal::None => self.on_key_calendar(code),
            Modal::Detail(id) => self.on_key_detail(code, id),
            Modal::Editor => self.on_key_editor(code),
        }
    }

    /// Keys with no modal open: navigation + open dialogs.
    fn on_key_calendar(&mut self, code: KeyCode) -> ScreenOutcome {
        match code {
            KeyCode::Char('d') => self.view_mode = DAY,
            KeyCode::Char('w') => self.view_mode = WEEK,
            KeyCode::Char('m') => self.view_mode = MONTH,
            KeyCode::Char('y') => self.view_mode = YEAR,
            KeyCode::Char('a') => self.view_mode = AGENDA,
            KeyCode::Char('t') => self.selected_day = TODAY,
            KeyCode::Left | KeyCode::Char('[') => self.page(false),
            KeyCode::Right | KeyCode::Char(']') => self.page(true),
            KeyCode::Up => {
                if self.view_mode == MONTH || self.view_mode == YEAR {
                    self.selected_day = self.selected_day.saturating_sub(7).max(1);
                } else {
                    self.cycle_event(false);
                }
            }
            KeyCode::Down => {
                if self.view_mode == MONTH || self.view_mode == YEAR {
                    self.selected_day = (self.selected_day + 7).min(DAY_COUNT);
                } else {
                    self.cycle_event(true);
                }
            }
            KeyCode::Char('n') => {
                self.editor = EditorState::new(self.selected_day);
                self.modal = Modal::Editor;
            }
            KeyCode::Char('e') => {
                if let Some(i) = self.selected_event.and_then(|id| self.index_of(id)) {
                    self.editor = EditorState::from_event(&self.events[i], self.categories[i]);
                    self.modal = Modal::Editor;
                } else {
                    return ScreenOutcome::with_toast(ToastLevel::Info, "No event selected");
                }
            }
            KeyCode::Enter => {
                if let Some(id) = self.selected_event {
                    self.modal = Modal::Detail(id);
                } else {
                    return ScreenOutcome::ignored();
                }
            }
            KeyCode::Char('x') | KeyCode::Delete => {
                return match self.delete_selected() {
                    Some(t) => {
                        ScreenOutcome::with_toast(ToastLevel::Warning, format!("Deleted {t}"))
                    }
                    None => ScreenOutcome::with_toast(ToastLevel::Info, "No event selected"),
                };
            }
            _ => return ScreenOutcome::ignored(),
        }
        self.clamp();
        ScreenOutcome::consumed()
    }

    /// Keys while the detail card is open.
    fn on_key_detail(&mut self, code: KeyCode, id: u64) -> ScreenOutcome {
        match code {
            KeyCode::Esc | KeyCode::Enter => self.modal = Modal::None,
            KeyCode::Char('e') => {
                if let Some(i) = self.index_of(id) {
                    self.editor = EditorState::from_event(&self.events[i], self.categories[i]);
                    self.modal = Modal::Editor;
                }
            }
            KeyCode::Char('x') | KeyCode::Delete => {
                self.selected_event = Some(id);
                let t = self.delete_selected();
                self.modal = Modal::None;
                return ScreenOutcome::with_toast(
                    ToastLevel::Warning,
                    format!("Deleted {}", t.unwrap_or_default()),
                );
            }
            _ => return ScreenOutcome::consumed(),
        }
        ScreenOutcome::consumed()
    }

    /// Keys while the editor dialog is open.
    fn on_key_editor(&mut self, code: KeyCode) -> ScreenOutcome {
        let focused = self.editor.focus.focused().unwrap_or(F_TITLE);
        match code {
            KeyCode::Esc => self.modal = Modal::None,
            KeyCode::Tab => self.editor.focus_step(true),
            KeyCode::BackTab => self.editor.focus_step(false),
            KeyCode::Down => self.editor.focus_step(true),
            KeyCode::Up => self.editor.focus_step(false),
            KeyCode::Enter => {
                if focused == F_SAVE {
                    let t = self.commit_editor();
                    self.modal = Modal::None;
                    return ScreenOutcome::with_toast(ToastLevel::Success, format!("Saved {t}"));
                } else if focused == F_CANCEL {
                    self.modal = Modal::None;
                } else if focused == F_DESC {
                    self.editor.description.insert_char('\n');
                } else {
                    self.editor.focus_step(true);
                }
            }
            KeyCode::Char(' ') => match focused {
                id if id == F_ALLDAY => self.editor.all_day = !self.editor.all_day,
                id if id == F_CALENDAR => {
                    self.editor.category = (self.editor.category + 1) % CATEGORIES.len();
                }
                id if id == F_SAVE => {
                    let t = self.commit_editor();
                    self.modal = Modal::None;
                    return ScreenOutcome::with_toast(ToastLevel::Success, format!("Saved {t}"));
                }
                id if id == F_CANCEL => self.modal = Modal::None,
                id if id == F_DESC => self.editor.description.insert_char(' '),
                _ => {
                    if let Some(t) = self.editor.focused_text() {
                        t.insert_char(' ');
                    }
                }
            },
            KeyCode::Left => self.editor_adjust(focused, -1),
            KeyCode::Right => self.editor_adjust(focused, 1),
            KeyCode::Backspace => {
                if focused == F_DESC {
                    self.editor.description.delete_backward();
                } else if let Some(t) = self.editor.focused_text() {
                    t.delete_backward();
                }
            }
            KeyCode::Char(c) => {
                if focused == F_DESC {
                    self.editor.description.insert_char(c);
                } else if let Some(t) = self.editor.focused_text() {
                    t.insert_char(c);
                } else {
                    return ScreenOutcome::ignored();
                }
            }
            _ => return ScreenOutcome::ignored(),
        }
        ScreenOutcome::consumed()
    }

    /// `←/→` on a focused editor control: nudge the time ±15m, step the date
    /// ±1 day, or cycle the category.
    fn editor_adjust(&mut self, focused: FocusId, dir: i32) {
        let step = |v: u16, d: i32| -> u16 {
            let n = i32::from(v) + d * 15;
            n.clamp(0, i32::from(MINUTES_PER_DAY)) as u16
        };
        let day_step = |v: u32, d: i32| -> u32 { (v as i32 + d).clamp(1, DAY_COUNT as i32) as u32 };
        match focused {
            id if id == F_START_TIME => {
                self.editor.start_min = step(self.editor.start_min, dir);
                self.editor.end_min = self.editor.end_min.max(self.editor.start_min);
            }
            id if id == F_END_TIME => {
                self.editor.end_min = step(self.editor.end_min, dir).max(self.editor.start_min);
            }
            id if id == F_START_DATE => {
                self.editor.start_day = day_step(self.editor.start_day, dir);
                self.editor.end_day = self.editor.end_day.max(self.editor.start_day);
            }
            id if id == F_END_DATE => {
                self.editor.end_day = day_step(self.editor.end_day, dir).max(self.editor.start_day);
            }
            id if id == F_CALENDAR => {
                let n = CATEGORIES.len() as i32;
                self.editor.category = ((self.editor.category as i32 + dir).rem_euclid(n)) as usize;
            }
            _ => {}
        }
    }

    /// Page the period backward / forward (Day ±1, Week ±7, clamped; the
    /// other modes have no per-period step).
    fn page(&mut self, forward: bool) {
        let delta: i32 = match self.view_mode {
            DAY => 1,
            WEEK => 7,
            _ => 0,
        };
        if delta == 0 {
            return;
        }
        let d = self.selected_day as i32 + if forward { delta } else { -delta };
        self.selected_day = d.clamp(1, DAY_COUNT as i32) as u32;
    }

    /// Keep every index in range — totality.
    fn clamp(&mut self) {
        self.view_mode = self.view_mode.min(AGENDA);
        self.selected_day = self.selected_day.clamp(1, DAY_COUNT);
        if let Some(id) = self.selected_event {
            if self.index_of(id).is_none() {
                self.selected_event = None;
            }
        }
    }

    // --- mouse ------------------------------------------------------------

    /// Drop pointer capture without applying a move or a click.
    pub(crate) fn cancel_drag(&mut self) {
        self.drag = None;
    }

    /// Only a real appointment can claim the gesture. Keep selection in
    /// the cached background until release so a press only paints feedback.
    pub(crate) fn on_press(&mut self, pos: Position, content: Rect) -> ScreenOutcome {
        if self.modal != Modal::None {
            self.drag = None;
            return ScreenOutcome::ignored();
        }
        let evs = &self.events;
        let body = Self::body_area(content);
        self.drag = None;
        let Some(id) = self.event_at(evs, body, pos) else {
            return ScreenOutcome::ignored();
        };
        let Some(event) = evs.iter().find(|e| e.id() == id) else {
            return ScreenOutcome::ignored();
        };
        let band = event.all_day() || event.multi_day();
        let (day, minute) = match self.view_mode {
            DAY if band => return ScreenOutcome::ignored(),
            DAY => (None, self.day_widget(evs).minute_at(body, pos)),
            WEEK if band => (self.week_widget(evs).band_day_at(body, pos), None),
            WEEK => (
                None,
                self.week_widget(evs).slot_at(body, pos).map(|(_, t)| t),
            ),
            MONTH => (
                self.month_widget(evs).day_at(body, pos).map(i64::from),
                None,
            ),
            _ => (None, None),
        };
        self.drag = Some(Drag {
            id,
            origin: pos,
            at: pos,
            moved: false,
            days: day
                .unwrap_or(event.day())
                .saturating_sub(event.day())
                .max(0),
            minutes: minute.unwrap_or(0).saturating_sub(event.start_min()),
        });
        ScreenOutcome::consumed()
    }

    /// Pointer moved while carrying an event — track it for the ghost.
    pub(crate) fn on_pointer_drag(&mut self, pos: Position, _content: Rect) -> ScreenOutcome {
        if let Some(d) = &mut self.drag {
            d.moved |= d.origin != pos;
            d.at = pos;
            return ScreenOutcome::consumed();
        }
        ScreenOutcome::ignored()
    }

    // Only a timed drop within the same day can keep the hour grid.
    // The previous slot must be captured before rescheduling the event.
    pub(crate) fn previous_slot(&self, at: Position, content: Rect) -> Option<Rect> {
        let drag = self.drag?;
        if self.view_mode != DAY || self.modal != Modal::None || at == drag.origin {
            return None;
        }
        let event = &self.events[self.index_of(drag.id)?];
        if event.all_day() || event.multi_day() || event.day() != i64::from(self.selected_day) {
            return None;
        }
        let widget = self.day_widget(&self.events);
        let body = Self::body_area(content);
        widget.minute_at(body, at)?;
        Some(widget.slot_rect(body, event.start_min(), event.end_min()))
    }

    fn themed_day<'a>(&self, theme: &Theme, evs: &'a [CalendarEvent<'a>]) -> DayView<'a> {
        self.day_widget(evs)
            .style(theme.body())
            .ruler_style(theme.caption())
            .header_style(theme.accent_text())
            .all_day_style(Style::new().fg(theme.warn).bg(theme.surface))
            .now_style(Style::new().fg(theme.err))
            .grid_style(theme.border())
            .selected_style(theme.selection())
    }

    pub(crate) fn repaint_day(
        &self,
        theme: &Theme,
        layer: &mut Frame<'_>,
        content: Rect,
        old: Rect,
    ) {
        self.themed_day(theme, &self.events).repaint_timed(
            Self::body_area(content),
            layer.buffer_mut(),
            &[old],
            rstui_core::Cell::EMPTY,
        );
    }

    /// Pointer released: drop the carried event onto the day/slot under it,
    /// preserving its duration.
    pub(crate) fn on_release(&mut self, pos: Position, content: Rect) -> ScreenOutcome {
        let Some(d) = self.drag else {
            return ScreenOutcome::ignored();
        };
        if pos == d.origin {
            self.drag = None;
            if !d.moved {
                self.selected_event = Some(d.id);
                self.modal = Modal::Detail(d.id);
            }
            return ScreenOutcome::consumed();
        }
        let target = self.index_of(d.id).and_then(|i| {
            self.drop_target(&self.events[i], content, pos)
                .map(|slot| (i, slot))
        });
        self.drag = None;
        if let Some((i, slot)) = target {
            let event = &mut self.events[i];
            event.reschedule(i64::from(slot.day), slot.minute);
            self.selected_event = Some(d.id);
            self.selected_day = slot.day;
            return ScreenOutcome::with_toast(
                ToastLevel::Info,
                format_inline!("Moved {}", event.title()),
            );
        }
        ScreenOutcome::consumed()
    }

    /// The preview and reducer use the same cell, hour window and frame
    /// inset. Leave room for multi-day events at the end of the month.
    fn drop_target(
        &self,
        event: &CalendarEvent<'_>,
        content: Rect,
        pos: Position,
    ) -> Option<DropTarget> {
        let body = Self::body_area(content);
        let last = DAY_COUNT
            .saturating_sub(event.span_days().saturating_sub(1))
            .max(1);
        let duration = event.duration_min();
        let grip = self.drag.filter(|d| d.id == event.id());
        let date = |day: i64| {
            day.saturating_sub(grip.map_or(0, |d| d.days))
                .clamp(1, i64::from(last))
        };
        let snap = |minute: u16| {
            if grip.is_some_and(|d| d.origin.y == pos.y) {
                return event.start_min();
            }
            minute
                .saturating_sub(grip.map_or(0, |d| d.minutes))
                .max(6 * 60)
                .min(MINUTES_PER_DAY - duration)
        };
        let end = |start: u16| start.saturating_add(duration.max(15)).min(MINUTES_PER_DAY);
        match self.view_mode {
            DAY => {
                let widget = self.day_widget(&self.events);
                let minute = snap(widget.minute_at(body, pos)?);
                Some(DropTarget {
                    day: self.selected_day.min(last),
                    minute: Some(minute),
                    rect: widget.slot_rect(body, minute, end(minute)),
                })
            }
            WEEK => {
                let widget = self.week_widget(&self.events);
                if event.all_day() || event.multi_day() {
                    let day = date(widget.band_day_at(body, pos)?);
                    let rect = widget.band_cell_rect(body, day);
                    return (!rect.is_empty()).then_some(DropTarget {
                        day: day as u32,
                        minute: None,
                        rect,
                    });
                }
                let (day, minute) = widget.slot_at(body, pos)?;
                let day = date(day);
                let minute = snap(minute);
                let rect = widget.slot_rect(body, day, minute, end(minute));
                (!rect.is_empty()).then_some(DropTarget {
                    day: day as u32,
                    minute: Some(minute),
                    rect,
                })
            }
            MONTH => {
                let widget = self.month_widget(&self.events);
                let day = date(i64::from(widget.day_at(body, pos)?)) as u32;
                Some(DropTarget {
                    day,
                    minute: None,
                    rect: widget.cell_rect(body, day),
                })
            }
            AGENDA => {
                let widget = self.agenda_widget(&self.events);
                let id = widget.event_at(body, pos)?;
                let other = &self.events[self.index_of(id)?];
                Some(DropTarget {
                    day: date(other.day()) as u32,
                    minute: None,
                    rect: widget.row_rect(body, pos),
                })
            }
            _ => None,
        }
    }

    /// A plain click (a release with no drag): the toolbar, then the active
    /// view's event / day hit-test, then the open modal.
    pub(crate) fn on_click(&mut self, pos: Position, content: Rect) -> ScreenOutcome {
        let evs = &self.events;
        let (nav_row, outer) = Self::split(content);
        let body = Block::bordered().inner(outer);

        // The editor modal: hit-test its field rects first (it is opaque).
        if self.modal == Modal::Editor {
            return self.editor_click(pos, content);
        }
        if let Modal::Detail(_) = self.modal {
            // Any click closes the detail card (it has no inner controls).
            self.modal = Modal::None;
            return ScreenOutcome::consumed();
        }

        // The toolbar.
        let period = self.period_label();
        let nav = self.nav_widget(&period);
        if let Some(t) = nav.target_at(nav_row, pos) {
            match t {
                NavTarget::Prev => self.page(false),
                NavTarget::Next => self.page(true),
                NavTarget::Today => self.selected_day = TODAY,
                NavTarget::New => {
                    self.editor = EditorState::new(self.selected_day);
                    self.modal = Modal::Editor;
                }
                NavTarget::Mode(i) => self.view_mode = i.min(AGENDA),
            }
            self.clamp();
            return ScreenOutcome::consumed();
        }

        // An event in the body opens its detail.
        if let Some(id) = self.event_at(evs, body, pos) {
            self.selected_event = Some(id);
            self.modal = Modal::Detail(id);
            return ScreenOutcome::consumed();
        }

        // Empty grid: select the day; Week/Day also seed a new event there.
        match self.view_mode {
            MONTH => {
                if let Some(dom) = self.month_widget(evs).day_at(body, pos) {
                    self.selected_day = dom.clamp(1, DAY_COUNT);
                    return ScreenOutcome::consumed();
                }
            }
            YEAR => {
                if let Some(_m) = self.year_widget(evs).month_at(body, pos) {
                    // One modelled month — selecting it just keeps the day.
                    return ScreenOutcome::consumed();
                }
            }
            WEEK => {
                if let Some((day, min)) = self.week_widget(evs).slot_at(body, pos) {
                    let day = (day.clamp(1, i64::from(DAY_COUNT))) as u32;
                    self.selected_day = day;
                    let mut ed = EditorState::new(day);
                    ed.start_min = min;
                    ed.end_min = (min.saturating_add(60)).min(MINUTES_PER_DAY);
                    self.editor = ed;
                    self.modal = Modal::Editor;
                    return ScreenOutcome::consumed();
                }
            }
            DAY => {
                if let Some(min) = self.day_widget(evs).minute_at(body, pos) {
                    let mut ed = EditorState::new(self.selected_day);
                    ed.start_min = min;
                    ed.end_min = (min.saturating_add(60)).min(MINUTES_PER_DAY);
                    self.editor = ed;
                    self.modal = Modal::Editor;
                    return ScreenOutcome::consumed();
                }
            }
            _ => {}
        }
        ScreenOutcome::ignored()
    }

    /// Hit-test the editor dialog's field rects (Save/Cancel act; a field
    /// focuses; the switch toggles; the calendar select cycles).
    fn editor_click(&mut self, pos: Position, content: Rect) -> ScreenOutcome {
        let area = Self::modal_inner(content);
        let ed = self.editor_widget();
        for &id in &EDITOR_ORDER {
            let field = focus_to_field(id);
            if self.editor.all_day && (id == F_START_TIME || id == F_END_TIME) {
                continue;
            }
            let r = ed.field_rect(field, area);
            if !r.is_empty() && r.contains(pos) {
                match id {
                    i if i == F_SAVE => {
                        let t = self.commit_editor();
                        self.modal = Modal::None;
                        return ScreenOutcome::with_toast(
                            ToastLevel::Success,
                            format!("Saved {t}"),
                        );
                    }
                    i if i == F_CANCEL => {
                        self.modal = Modal::None;
                        return ScreenOutcome::consumed();
                    }
                    i if i == F_ALLDAY => {
                        self.editor.focus.focus(id);
                        self.editor.all_day = !self.editor.all_day;
                    }
                    i if i == F_CALENDAR => {
                        self.editor.focus.focus(id);
                        self.editor.category = (self.editor.category + 1) % CATEGORIES.len();
                    }
                    _ => {
                        self.editor.focus.focus(id);
                    }
                }
                return ScreenOutcome::consumed();
            }
        }
        // A click outside any field but inside the dialog is swallowed
        // (the modal is opaque); nothing changes.
        ScreenOutcome::consumed()
    }

    /// Wheel scroll: Agenda scrolls; Month/Day step the day; otherwise noop.
    pub(crate) fn on_scroll(&mut self, up: bool) {
        if self.modal != Modal::None {
            return;
        }
        match self.view_mode {
            AGENDA => {
                let evs = &self.events;
                let rows = self.agenda_widget(evs).row_count();
                if up {
                    self.agenda_off = self.agenda_off.saturating_sub(1);
                } else {
                    self.agenda_off = (self.agenda_off + 1).min(rows.saturating_sub(1));
                }
            }
            DAY | MONTH | WEEK => {
                if up {
                    self.selected_day = self.selected_day.saturating_sub(1).max(1);
                } else {
                    self.selected_day = (self.selected_day + 1).min(DAY_COUNT);
                }
            }
            _ => {}
        }
    }

    /// A paste lands in the focused editor text field (when the editor is up).
    pub(crate) fn on_paste(&mut self, text: &str) {
        if self.modal != Modal::Editor {
            return;
        }
        if self.editor.focus.focused() == Some(F_DESC) {
            self.editor.description.insert_str(text);
        } else if let Some(t) = self.editor.focused_text() {
            t.insert_str(text);
        }
    }

    // --- geometry shared by render + hit-tests ----------------------------

    /// Toolbar row (row 0) and the body area beneath it — the one split both
    /// `view` and the hit-tests derive from, so they cannot disagree.
    fn split(content: Rect) -> (Rect, Rect) {
        let [nav, body] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(content);
        (nav, body)
    }

    /// The body rect alone.
    fn body_area(content: Rect) -> Rect {
        Block::bordered().inner(Self::split(content).1)
    }

    /// The editor modal's inner content rect for `content` (the screen area).
    fn modal_inner(content: Rect) -> Rect {
        let m = rstui_widgets::Modal::new()
            .block(Block::bordered())
            .width(Constraint::Percentage(70))
            .height(Constraint::Percentage(80));
        m.inner(content)
    }

    /// The detail modal's inner rect.
    fn detail_inner(content: Rect) -> Rect {
        let m = rstui_widgets::Modal::new()
            .block(Block::bordered())
            .width(Constraint::Percentage(50))
            .height(Constraint::Percentage(50));
        m.inner(content)
    }

    // --- widget constructors (one geometry, render + hit-test share) ------

    fn nav_widget<'a>(&self, label: &'a str) -> DateNavigator<'a> {
        DateNavigator::new(label).mode(self.view_mode)
    }

    fn month_widget<'a>(&self, evs: &'a [CalendarEvent<'a>]) -> MonthView<'a> {
        MonthView::new(2026, 5, DAY_COUNT, WEEKDAY_OF_FIRST)
            .events(evs)
            .first_day(1)
            .selected(Some(self.selected_day))
            .today(Some(TODAY))
    }

    fn week_widget<'a>(&self, evs: &'a [CalendarEvent<'a>]) -> WeekView<'a> {
        let (lo, _hi) = self.week_window();
        WeekView::new(i64::from(lo), 7)
            .events(evs)
            .day_labels(&WEEK_DAY_LABELS)
            .today(Some(i64::from(TODAY)))
            .hours(6, 22)
            .now(Some(NOW_MIN))
            .selected_event(self.selected_event)
    }

    fn day_widget<'a>(&self, evs: &'a [CalendarEvent<'a>]) -> DayView<'a> {
        DayView::new(i64::from(self.selected_day))
            .events(evs)
            .hours(6, 22)
            .now(if self.selected_day == TODAY {
                Some(NOW_MIN)
            } else {
                None
            })
            .selected_event(self.selected_event)
    }

    fn year_widget<'a>(&self, _evs: &'a [CalendarEvent<'a>]) -> YearView<'a> {
        // Hand it the caller-owned 2026 month facts — without `.months(...)`
        // YearView has nothing to lay out and renders blank.
        YearView::new(2026)
            .months(&MONTHS_2026)
            .first_weekday(0)
            .today(Some((5, TODAY)))
            .selected(Some((5, self.selected_day)))
    }

    fn agenda_widget<'a>(&self, evs: &'a [CalendarEvent<'a>]) -> AgendaView<'a> {
        AgendaView::new(evs)
            .offset(self.agenda_off)
            .selected(self.selected_event)
            .empty_text("No upcoming events")
    }

    fn editor_widget(&self) -> EventEditor<'static> {
        EventEditor::new()
            .title(if self.editor.edit_id.is_some() {
                "Edit event"
            } else {
                "New event"
            })
            .all_day(self.editor.all_day)
            .help("Tab move · Space toggle · ←→ adjust · ⏎ save · Esc cancel")
    }

    /// Find the event under `pos` for the active view.
    fn event_at(&self, evs: &[CalendarEvent<'_>], body: Rect, pos: Position) -> Option<u64> {
        match self.view_mode {
            DAY => {
                let view = self.day_widget(evs);
                view.band_event_at(body, pos)
                    .or_else(|| view.event_at(body, pos))
            }
            WEEK => {
                let view = self.week_widget(evs);
                view.band_event_at(body, pos)
                    .or_else(|| view.event_at(body, pos))
            }
            MONTH => self.month_widget(evs).event_at(body, pos),
            AGENDA => self.agenda_widget(evs).event_at(body, pos),
            _ => None,
        }
    }

    // --- labels (the only "date math": a static-table lookup) -------------

    /// The weekday name of `selected_day`.
    fn weekday_name(&self) -> &'static str {
        let wd = (WEEKDAY_OF_FIRST + (self.selected_day - 1)) % 7;
        WEEKDAYS[wd as usize]
    }

    /// The toolbar's centred period label, per view mode.
    fn period_label(&self) -> InlineText {
        match self.view_mode {
            DAY => format_inline!(
                "{} {} {} 2026",
                self.weekday_name(),
                self.selected_day,
                MONTHS[4]
            ),
            WEEK => {
                let (lo, hi) = self.week_window();
                format_inline!("{} {}–{} 2026", MONTHS[4], lo, hi)
            }
            YEAR => format_inline!("2026"),
            AGENDA => format_inline!("Agenda · {} 2026", MONTHS[4]),
            _ => format_inline!("{} 2026", MONTHS[4]),
        }
    }

    // --- render -----------------------------------------------------------

    /// Draw the calendar. `tick` is unused (deterministic — no animation).
    pub(crate) fn view(&self, theme: &Theme, _tick: u64, frame: &mut Frame<'_>, area: Rect) {
        let evs = &self.events;
        let (nav_row, body) = Self::split(area);

        // The toolbar.
        let period = self.period_label();
        frame.render_widget(
            self.nav_widget(&period)
                .style(Style::new().fg(theme.text).bg(theme.raised))
                .label_style(Style::new().fg(theme.accent).bg(theme.raised))
                .button_style(Style::new().fg(theme.dim).bg(theme.raised))
                .selected_style(theme.selection()),
            nav_row,
        );

        // The active view inside a titled, themed block.
        let title = match self.view_mode {
            DAY => " Day ",
            WEEK => " Week ",
            MONTH => " Month ",
            YEAR => " Year ",
            _ => " Agenda ",
        };
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .title_str(title)
            .title_style(theme.accent_text())
            .border_style(theme.border())
            .style(theme.body());

        match self.view_mode {
            DAY => frame.render_widget(
                self.themed_day(theme, evs)
                    .day_label(period.as_str())
                    .block(block),
                body,
            ),
            WEEK => frame.render_widget(
                self.week_widget(evs)
                    .block(block)
                    .style(theme.body())
                    .grid_style(theme.border())
                    .ruler_style(theme.caption())
                    .header_style(theme.accent_text())
                    .all_day_style(Style::new().fg(theme.warn).bg(theme.surface))
                    .now_style(Style::new().fg(theme.err))
                    .selected_style(theme.selection()),
                body,
            ),
            MONTH => frame.render_widget(
                self.month_widget(evs)
                    .block(block)
                    .style(theme.body())
                    .header_style(theme.accent_text())
                    .weekday_style(theme.caption())
                    .selected_style(theme.selection())
                    .today_style(Style::new().fg(theme.warn).bg(theme.surface).bold())
                    .grid_style(theme.border()),
                body,
            ),
            YEAR => frame.render_widget(
                self.year_widget(evs)
                    .block(block)
                    .style(theme.body())
                    .header_style(theme.accent_text())
                    .title_style(theme.caption()),
                body,
            ),
            _ => frame.render_widget(
                self.agenda_widget(evs)
                    .block(block)
                    .style(theme.body())
                    .day_header_style(theme.accent_text())
                    .time_style(theme.caption())
                    .selected_style(theme.selection()),
                body,
            ),
        }

        // The footer hint line over the body's bottom-left (so the screen
        // explains itself even with no modal).
        let hint =
            "d/w/m/y/a view · ←→ page · t today · ↑↓ event · n new · e edit · ⏎ open · x delete";
        if !area.is_empty() {
            frame.buffer_mut().set_str_clipped(
                Position::new(area.x, area.bottom() - 1),
                area.width,
                hint,
                Style::new().fg(theme.dim),
            );
        }

        // Modals over the whole screen area.
        match self.modal {
            Modal::None => {}
            Modal::Detail(id) => self.view_detail(theme, frame, area, id),
            Modal::Editor => self.view_editor(theme, frame, area),
        }
    }

    /// The stable calendar stays cached while the pointer moves. A
    /// one-row appointment still needs a legible title, so only frame
    /// the ghost when a title fits between its borders.
    pub(crate) fn view_drag(&self, theme: &Theme, frame: &mut Frame<'_>, area: Rect) {
        let Some(d) = self.drag else {
            return;
        };
        if !area.contains(d.at) {
            return;
        }
        if d.at == d.origin {
            // A selected appointment already uses the selection colors.
            // Keep the grab visible on the very first pointer report.
            frame.buffer_mut().set_style(
                Rect::new(d.at.x, d.at.y, 1, 1),
                theme
                    .selection()
                    .add_modifier(rstui_core::Modifier::REVERSED),
            );
            return;
        }
        let Some(i) = self.index_of(d.id) else {
            return;
        };
        let event = &self.events[i];
        let Some(target) = self.drop_target(event, area, d.at) else {
            // Never advertise a release over a blank day or frame as valid.
            frame
                .buffer_mut()
                .set_str_clipped(d.at, 1, "×", theme.selection());
            return;
        };
        let label = event.title();
        let rect = target.rect;
        let buf = frame.buffer_mut();
        let mut ghost = Block::new().style(theme.selection());
        if rect.height >= 3 && rect.width >= 3 {
            ghost = ghost
                .borders(rstui_widgets::Borders::ALL)
                .border_type(BorderType::Thick)
                .border_style(theme.border_focused());
        }
        ghost.render_opaque(rect, buf);
        Paragraph::render_plain(
            label,
            theme.selection(),
            Some(Wrap { trim: true }),
            ghost.inner(rect),
            buf,
        );
    }

    /// The [`EventCard`] detail modal.
    fn view_detail(&self, theme: &Theme, frame: &mut Frame<'_>, area: Rect, id: u64) {
        let modal = rstui_widgets::Modal::new()
            .block(
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .title_str(" Event · e edit · x delete · Esc close ")
                    .title_style(theme.accent_text())
                    .border_style(theme.border_focused())
                    .style(theme.body()),
            )
            .width(Constraint::Percentage(50))
            .height(Constraint::Percentage(50))
            .style(theme.body())
            .backdrop_style(Style::new().bg(theme.base));
        frame.render_widget(modal, area);
        let inner = Self::detail_inner(area);
        if inner.is_empty() {
            return;
        }
        let Some(i) = self.index_of(id) else {
            return;
        };
        let evs = &self.events;
        let ev = &evs[i];
        let day_label = format_inline!(
            "{} {} {} 2026",
            {
                let wd = (WEEKDAY_OF_FIRST + (ev.day() as u32 - 1)) % 7;
                WEEKDAYS[wd as usize]
            },
            ev.day(),
            MONTHS[4]
        );
        frame.render_widget(
            EventCard::new(ev)
                .day_label(day_label.as_str())
                .style(theme.body())
                .title_style(theme.heading())
                .time_style(theme.accent_text())
                .location_style(theme.caption())
                .divider_style(theme.border()),
            inner,
        );
    }

    /// The [`EventEditor`] dialog with the real controls drawn into its rects.
    fn view_editor(&self, theme: &Theme, frame: &mut Frame<'_>, area: Rect) {
        let modal = rstui_widgets::Modal::new()
            .block(
                Block::bordered()
                    .border_type(BorderType::Rounded)
                    .title(Line::from(" Event editor ").style(theme.accent_text()))
                    .border_style(theme.border_focused())
                    .style(theme.body()),
            )
            .width(Constraint::Percentage(70))
            .height(Constraint::Percentage(80))
            .style(theme.body())
            .backdrop_style(Style::new().bg(theme.base));
        frame.render_widget(modal, area);
        let inner = Self::modal_inner(area);
        if inner.is_empty() {
            return;
        }

        let editor = self.editor_widget();
        // The editor draws the heading, labels, divider, buttons & help.
        frame.render_widget(
            editor
                .clone()
                .style(theme.body())
                .label_style(theme.caption())
                .help_style(theme.caption()),
            inner,
        );

        let is = |id: FocusId| self.editor.focus.is_focused(id);
        let focus_style = theme.focus_field();

        // Title.
        let r = editor.field_rect(EventEditorField::Title, inner);
        if !r.is_empty() {
            frame.render_widget(
                Input::new(&self.editor.title)
                    .focused(is(F_TITLE))
                    .placeholder("Event title")
                    .style(theme.body())
                    .focus_style(focus_style)
                    .placeholder_style(theme.caption()),
                r,
            );
        }
        // All-day switch.
        let r = editor.field_rect(EventEditorField::AllDay, inner);
        if !r.is_empty() {
            frame.render_widget(
                Switch::new()
                    .on(self.editor.all_day)
                    .focused(is(F_ALLDAY))
                    .on_label("yes")
                    .off_label("no")
                    .style(theme.body())
                    .focus_style(focus_style),
                r,
            );
        }
        // Start date.
        let r = editor.field_rect(EventEditorField::StartDate, inner);
        if !r.is_empty() {
            frame.render_widget(
                DatePicker::new(2026, 5, DAY_COUNT, WEEKDAY_OF_FIRST)
                    .selected(Some(self.editor.start_day))
                    .today(Some(TODAY))
                    .open(false)
                    .focused(is(F_START_DATE))
                    .style(theme.body())
                    .focus_style(focus_style)
                    .selected_style(theme.selection()),
                r,
            );
        }
        // Start time (hidden when all-day — field_rect is then zero).
        let r = editor.field_rect(EventEditorField::StartTime, inner);
        if !r.is_empty() {
            frame.render_widget(
                TimePicker::new(self.editor.start_min)
                    .open(false)
                    .focused(is(F_START_TIME))
                    .step_min(15)
                    .style(theme.body())
                    .focus_style(focus_style)
                    .selected_style(theme.selection()),
                r,
            );
        }
        // End date.
        let r = editor.field_rect(EventEditorField::EndDate, inner);
        if !r.is_empty() {
            frame.render_widget(
                DatePicker::new(2026, 5, DAY_COUNT, WEEKDAY_OF_FIRST)
                    .selected(Some(self.editor.end_day))
                    .today(Some(TODAY))
                    .open(false)
                    .focused(is(F_END_DATE))
                    .style(theme.body())
                    .focus_style(focus_style)
                    .selected_style(theme.selection()),
                r,
            );
        }
        // End time.
        let r = editor.field_rect(EventEditorField::EndTime, inner);
        if !r.is_empty() {
            frame.render_widget(
                TimePicker::new(self.editor.end_min)
                    .open(false)
                    .focused(is(F_END_TIME))
                    .step_min(15)
                    .style(theme.body())
                    .focus_style(focus_style)
                    .selected_style(theme.selection()),
                r,
            );
        }
        // Location.
        let r = editor.field_rect(EventEditorField::Location, inner);
        if !r.is_empty() {
            frame.render_widget(
                Input::new(&self.editor.location)
                    .focused(is(F_LOCATION))
                    .placeholder("Where")
                    .style(theme.body())
                    .focus_style(focus_style)
                    .placeholder_style(theme.caption()),
                r,
            );
        }
        // Calendar / category select.
        let r = editor.field_rect(EventEditorField::Calendar, inner);
        if !r.is_empty() {
            frame.render_widget(
                Select::new(CATEGORIES)
                    .selected(Some(self.editor.category))
                    .open(false)
                    .focused(is(F_CALENDAR))
                    .style(theme.body())
                    .focus_style(focus_style)
                    .highlight_style(theme.selection()),
                r,
            );
        }
        // Description (multi-line editor).
        let r = editor.field_rect(EventEditorField::Description, inner);
        if !r.is_empty() {
            frame.render_widget(
                Editor::new(&self.editor.description)
                    .focused(is(F_DESC))
                    .style(theme.body())
                    .focus_style(theme.border_focused())
                    .block(
                        Block::bordered()
                            .border_type(BorderType::Rounded)
                            .border_style(if is(F_DESC) {
                                theme.border_focused()
                            } else {
                                theme.border()
                            }),
                    ),
                r,
            );
        }
        // A small live read-out under the buttons (Start/End summary).
        let bar = editor.field_rect(EventEditorField::Save, inner);
        if !bar.is_empty() && bar.y + 2 < inner.bottom() {
            let summary = if self.editor.all_day {
                format!(
                    "{} {}–{} (all day) · {}",
                    MONTHS[4],
                    self.editor.start_day,
                    self.editor.end_day,
                    CATEGORIES[self.editor.category.min(CATEGORIES.len() - 1)]
                )
            } else {
                format!(
                    "{} {} {}–{} {} · {}",
                    MONTHS[4],
                    self.editor.start_day,
                    time_label(self.editor.start_min),
                    self.editor.end_day,
                    time_label(self.editor.end_min),
                    CATEGORIES[self.editor.category.min(CATEGORIES.len() - 1)]
                )
            };
            frame.render_widget(
                Paragraph::new(Line::from(summary.fg(theme.dim)))
                    .wrap(Wrap { trim: true })
                    .style(theme.caption()),
                Rect::new(inner.x, bar.y + 1, inner.width, 1),
            );
        }
    }
}

/// Map a focus id to its [`EventEditorField`] (the editor click hit-test).
fn focus_to_field(id: FocusId) -> EventEditorField {
    match id {
        i if i == F_TITLE => EventEditorField::Title,
        i if i == F_ALLDAY => EventEditorField::AllDay,
        i if i == F_START_DATE => EventEditorField::StartDate,
        i if i == F_START_TIME => EventEditorField::StartTime,
        i if i == F_END_DATE => EventEditorField::EndDate,
        i if i == F_END_TIME => EventEditorField::EndTime,
        i if i == F_LOCATION => EventEditorField::Location,
        i if i == F_CALENDAR => EventEditorField::Calendar,
        i if i == F_DESC => EventEditorField::Description,
        i if i == F_SAVE => EventEditorField::Save,
        _ => EventEditorField::Cancel,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Rect {
        Rect::new(23, 2, 376, 116)
    }

    fn pick(state: &mut State, mode: usize, id: u64) -> Position {
        state.view_mode = mode;
        let (_, outer) = State::split(area());
        // Ask the framed widget directly, independent of the shell hit test.
        let frame = Block::bordered();
        let pos = match mode {
            DAY => {
                let view = state.day_widget(&state.events).block(frame);
                outer
                    .positions()
                    .find(|&p| view.event_at(outer, p) == Some(id))
            }
            WEEK => {
                let view = state.week_widget(&state.events).block(frame);
                outer
                    .positions()
                    .find(|&p| view.event_at(outer, p) == Some(id))
            }
            MONTH => {
                let view = state.month_widget(&state.events).block(frame);
                outer
                    .positions()
                    .find(|&p| view.event_at(outer, p) == Some(id))
            }
            _ => unreachable!(),
        }
        .expect("appointment on screen");
        assert!(state.on_press(pos, area()).handled);
        assert_eq!(state.drag.unwrap().id, id);
        pos
    }

    #[test]
    fn a_click_opens_the_details_and_does_not_reschedule_the_event() {
        for mode in [DAY, WEEK, MONTH] {
            let mut state = State::new();
            let pos = pick(&mut state, mode, 1);
            assert!(state.on_release(pos, area()).toast.is_none());
            assert_eq!(state.modal, Modal::Detail(1));
            assert_eq!(state.events[0].start_min(), 540);
            assert_eq!(state.events[0].day(), 14);
        }
    }

    #[test]
    fn month_hit_test_preview_and_release_share_framed_geometry() {
        let (_, outer) = State::split(area());
        let mut state = State::new();
        pick(&mut state, MONTH, 1);
        let view = state.month_widget(&state.events).block(Block::bordered());
        for day in 1..=DAY_COUNT {
            let cell = view.cell_rect(outer, day);
            for point in [
                cell.position(),
                Position::new(cell.right() - 1, cell.bottom() - 1),
            ] {
                let slot = state.drop_target(&state.events[0], area(), point).unwrap();
                assert_eq!(slot.day, day);
                assert_eq!(slot.rect, cell);
            }
        }
        let pos = view.cell_rect(outer, 31).position();
        state.on_pointer_drag(pos, area());
        state.on_release(pos, area());
        assert_eq!(state.events[0].day(), 31);
        assert_eq!(state.events[0].start_min(), 540);
        assert!(state.drag.is_none());
    }

    #[test]
    fn timed_drops_follow_the_first_and_last_grid_cells_and_ignore_the_frame() {
        let (_, outer) = State::split(area());
        for mode in [DAY, WEEK] {
            for last in [false, true] {
                let mut state = State::new();
                pick(&mut state, mode, 1);
                let day = state.day_widget(&state.events).block(Block::bordered());
                let week = state.week_widget(&state.events).block(Block::bordered());
                let grid = if mode == WEEK {
                    week.body(outer)
                } else {
                    day.body(outer)
                };
                let pos = if last {
                    Position::new(grid.right() - 1, grid.bottom() - 1)
                } else {
                    grid.position()
                };
                let (expected_day, start) = if mode == WEEK {
                    week.slot_at(outer, pos).unwrap()
                } else {
                    (14, day.minute_at(outer, pos).unwrap())
                };
                let rect = if mode == WEEK {
                    week.slot_rect(outer, expected_day, start, start + 30)
                } else {
                    day.slot_rect(outer, start, start + 30)
                };
                assert!(
                    state
                        .drop_target(&state.events[0], area(), outer.position())
                        .is_none()
                );
                let target = state.drop_target(&state.events[0], area(), pos).unwrap();
                assert_eq!(target.rect, rect);
                state.on_pointer_drag(pos, area());
                state.on_release(pos, area());
                assert_eq!(state.events[0].day(), expected_day);
                assert_eq!(state.events[0].start_min(), start);
                assert_eq!(state.events[0].duration_min(), 30);
            }
        }
    }

    #[test]
    fn blank_dates_and_cancelled_or_returned_drags_never_open_or_move_an_event() {
        let mut state = State::new();
        let (_, frame) = State::split(area());
        let origin = pick(&mut state, MONTH, 1);
        let first = state
            .month_widget(&state.events)
            .block(Block::bordered())
            .cell_rect(frame, 1);
        let blank = Position::new(frame.x + 1, first.y);
        assert!(state.drop_target(&state.events[0], area(), blank).is_none());
        for (release, cancel) in [(blank, false), (origin, false), (first.position(), true)] {
            assert!(state.on_press(origin, area()).handled);
            state.on_pointer_drag(blank, area());
            if cancel {
                state.cancel_drag();
            }
            assert!(state.on_release(release, area()).toast.is_none());
            assert_eq!(state.modal, Modal::None);
            assert_eq!(state.events[0].day(), 14);
            assert!(state.drag.is_none());
        }
        state.view_mode = YEAR;
        assert!(!state.on_press(first.position(), area()).handled);
    }

    #[test]
    fn horizontal_drag_holds_the_original_minute() {
        let mut state = State::new();
        state.view_mode = WEEK;
        let view = state.week_widget(&state.events);
        let body = State::body_area(area());
        let block = view.slot_rect(body, 14, 540, 570);
        let target = view.slot_rect(body, 15, 540, 570);
        let start = Position::new(block.x, block.bottom() - 1);
        let end = Position::new(target.x, start.y);
        assert!(state.on_press(start, area()).handled);
        assert_eq!(state.drag.unwrap().id, 1);
        state.on_pointer_drag(end, area());
        assert!(state.on_release(end, area()).toast.is_some());
        assert_eq!(state.events[0].day(), 15);
        assert_eq!(state.events[0].start_min(), 540);
    }

    #[test]
    fn all_day_drop_keeps_the_grabbed_day_of_a_long_event_under_the_pointer() {
        let mut state = State::new();
        state.selected_day = 19;
        state.view_mode = WEEK;
        let view = state.week_widget(&state.events);
        let body = State::body_area(area());
        let start = view.band_cell_rect(body, 20).position();
        let end = view.band_cell_rect(body, 22).position();
        let rect = view.band_cell_rect(body, 21);
        let timed = view.body(body).position();
        assert!(state.on_press(start, area()).handled);
        assert_eq!(state.drag.unwrap().id, 5);
        assert!(state.drop_target(&state.events[4], area(), timed).is_none());
        let target = state.drop_target(&state.events[4], area(), end).unwrap();
        assert_eq!(target.rect, rect);
        state.on_pointer_drag(end, area());
        assert!(state.on_release(end, area()).toast.is_some());
        assert_eq!(state.events[4].day(), 21);
        assert_eq!(state.events[4].end_day(), 23);
        assert!(state.events[4].all_day());
    }

    #[test]
    fn agenda_drop_uses_the_target_rows_date_and_keeps_the_original_time() {
        let mut state = State::new();
        state.view_mode = AGENDA;
        let body = State::body_area(area());
        let agenda = state.agenda_widget(&state.events);
        let pos = |id| {
            (body.top()..body.bottom())
                .map(|y| Position::new(body.x, y))
                .find(|&p| agenda.event_at(body, p) == Some(id))
                .unwrap()
        };
        let (from, to) = (pos(1), pos(7));
        assert!(state.on_press(from, area()).handled);
        state.on_pointer_drag(to, area());
        assert!(state.on_release(to, area()).toast.is_some());
        assert_eq!(state.events[0].day(), 11);
        assert_eq!(state.events[0].start_min(), 540);
    }

    #[test]
    fn event_categories_survive_creation_edit_theme_change_and_deletion() {
        let mut state = State::new();
        let count = state.events.len();
        state.editor.category = 3;
        state.commit_editor();
        assert_eq!(state.events.len(), count + 1);
        let id = state.selected_event.unwrap();
        state.editor.edit_id = Some(id);
        state.editor.category = 2;
        state.commit_editor();
        let light = Theme::new(crate::theme::Mode::Light);
        state.set_theme(&light);
        assert_eq!(state.events[count].color(), light.ok);
        state.selected_event = Some(1);
        state.delete_selected();
        assert_eq!(state.events.len(), state.categories.len());
        state.set_theme(&light);
        for (e, &cat) in state.events.iter().zip(&state.categories) {
            assert_eq!(e.color(), category_color(&light, cat));
        }
    }
}
