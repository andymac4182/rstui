//! Input and storage adapters. All I/O is performed by worker commands.
use rstui::{
    data::{
        Cancellation,
        storage::{DEFAULT_LIMIT, read_json},
    },
    prelude::*,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io,
    path::PathBuf,
    sync::Arc,
};

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Issue {
    id: u64,
    room: String,
    subject: String,
    #[serde(default)]
    owner: String,
    #[serde(default)]
    replies: u32,
    #[serde(default)]
    body: String,
}

#[derive(Debug, Clone)]
pub enum Source {
    Demo,
    File(PathBuf),
    Offline(Document),
    #[cfg(feature = "http")]
    Url(String, Arc<std::sync::OnceLock<rstui::data::HttpClient>>),
}
const RECORD_LIMIT: usize = 256 * 1024;
fn is_lines(path: &std::path::Path) -> bool {
    matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("jsonl" | "ndjson")
    )
}

fn collect_lines(
    mut reader: JsonLines<impl io::BufRead>,
    cancel: &Cancellation,
) -> Result<Vec<Issue>, DataError> {
    let mut rows = Vec::new();
    while !cancel.cancelled() {
        let Some(row) = reader.read()? else {
            return Ok(rows);
        };
        rows.push(row);
    }
    Err(io::Error::from(io::ErrorKind::Interrupted).into())
}

impl Source {
    fn fetch(
        &self,
        cancel: &Cancellation,
        previous: Option<&Arc<Catalog>>,
    ) -> Result<Arc<Catalog>, DataError> {
        let items = match self {
            Self::Demo => {
                let topics = [
                    (
                        "Release checklist",
                        "The ARM and Intel builds passed. Can someone try the update on a clean machine?",
                    ),
                    (
                        "Review streaming updates",
                        "The stream catches up after reconnecting. Please check that unread counts stay in sync.",
                    ),
                    (
                        "Plan next sprint",
                        "I moved the table work into this sprint. We still need an owner for keyboard navigation.",
                    ),
                    (
                        "Add keyboard navigation",
                        "Tab now returns to the channel list. Try it from a filtered view and a new draft.",
                    ),
                    (
                        "Investigate slow builds",
                        "The cold build spends most of its time linking. I posted timings from both runners.",
                    ),
                    (
                        "Refresh documentation",
                        "The setup guide now covers offline mode. Please test the steps with a fresh checkout.",
                    ),
                    (
                        "Validate the release candidate",
                        "The new build is ready for a second pass. Try resizing while the history loads.",
                    ),
                    (
                        "Follow up on feedback",
                        "Two people asked for a shortcut to jump to unread rooms. I added a proposal.",
                    ),
                ];
                let owners = ["sam", "mei", "alex", "aria", "imani", "kai", "robin"];
                let mut issues = Vec::with_capacity(10_000);
                for i in 0..10_000 {
                    if i % 256 == 0 && cancel.cancelled() {
                        return Err(io::Error::from(io::ErrorKind::Interrupted).into());
                    }
                    let (subject, preview) = topics[i % topics.len()];
                    let owner = owners[(i * 3) % owners.len()];
                    issues.push(Issue {
                        id: 1 + i as u64,
                        room: format!("#team-{i:04}"),
                        subject: subject.into(),
                        owner: owner.into(),
                        replies: ((i * 19 + 7) % 251) as u32,
                        body: format!(
                            "{preview}\n\n@{owner} is following this thread in #team-{i:04}."
                        ),
                    });
                }
                Ok(issues)
            }
            Self::Offline(file) => {
                let (snapshot, _) = file.load::<Snapshot<Vec<Issue>>>()?;
                snapshot.map(|s| s.rooms).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, "no saved feed at this path").into()
                })
            }
            Self::File(path) if is_lines(path) => {
                let input = io::BufReader::new(std::fs::File::open(path)?);
                collect_lines(
                    JsonLines::new(input, RECORD_LIMIT).with_total_limit(DEFAULT_LIMIT),
                    cancel,
                )
            }
            Self::File(path) => read_json(std::fs::File::open(path)?, DEFAULT_LIMIT),
            #[cfg(feature = "http")]
            Self::Url(url, client) => {
                if client.get().is_none() {
                    let _ = client.set(rstui::data::HttpClient::new(
                        std::time::Duration::from_secs(15),
                    )?);
                }
                let client = client.get().expect("initialized HTTP client");
                let path = url.split(['?', '#']).next().unwrap_or_default();
                if is_lines(std::path::Path::new(path)) {
                    collect_lines(client.get_json_lines(url, RECORD_LIMIT)?, cancel)
                } else {
                    // The source is fixed for the lifetime of this inbox. A
                    // validator never leaves the session or enters a snapshot.
                    use rstui::data::http::Revalidated;
                    let tag = previous.and_then(|p| p.tag.as_deref());
                    return match client.get_if_changed(url, tag)? {
                        Revalidated::Unchanged => previous.cloned().ok_or(DataError::InvalidTag),
                        Revalidated::Modified { value, tag } => {
                            Catalog::build(value, tag, previous)
                        }
                    };
                }
            }
        }?;
        Catalog::build(items, None, previous)
    }
}

// The cache contains no preferences or source URLs.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot<T> {
    rooms: T,
}

/// Local user choices are kept separately from the feed.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preferences {
    selected: Option<u64>,
    starred: BTreeSet<u64>,
    notes: BTreeMap<u64, String>,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub source: Source,
    pub storage: Document,
    pub cache: Option<Document>,
}
impl Config {
    pub fn restore(
        &self,
        cache: &Document,
    ) -> Result<(Option<Board>, DocumentRevision), DataError> {
        let (saved, token) = cache.load::<Snapshot<Vec<Issue>>>()?;
        let board = saved
            .map(|snapshot| self.board(Catalog::build(snapshot.rooms, None, None)?, true))
            .transpose()?;
        Ok((board, token))
    }

    pub(super) fn load(
        &self,
        cancel: &Cancellation,
        cache: Option<&DocumentRevision>,
        previous: Option<&Arc<Catalog>>,
    ) -> Result<Board, DataError> {
        let mut board = self.board(
            self.source.fetch(cancel, previous)?,
            matches!(self.source, Source::Offline(_)),
        )?;
        let changed = previous
            .is_none_or(|p| !Arc::ptr_eq(p, &board.catalog) && p.items != board.catalog.items);
        if let Some(token) = cache.filter(|_| changed && !cancel.cancelled()) {
            // A full disk or competing cache writer must not hide good data.
            match token.save(&Snapshot {
                rooms: &board.catalog.items,
            }) {
                Ok(next) => board.next_cache = Some(next),
                Err(err) => {
                    board.cache_error = Some(format!("Feed cache was not updated. {err}").into())
                }
            }
        }
        Ok(board)
    }

    fn board(&self, catalog: Arc<Catalog>, offline: bool) -> Result<Board, DataError> {
        let (prefs, revision) = self.storage.load::<Preferences>()?;
        Ok(Board {
            catalog,
            prefs: Arc::new(prefs.unwrap_or_default()),
            offline,
            next_cache: None,
            cache_error: None,
            revision,
        })
    }
}

#[derive(Debug)]
pub(super) struct Catalog {
    items: Vec<Issue>,
    ids: HashMap<u64, usize>,
    tag: Option<String>,
}

impl Catalog {
    fn build(
        mut items: Vec<Issue>,
        tag: Option<String>,
        previous: Option<&Arc<Self>>,
    ) -> Result<Arc<Self>, DataError> {
        for item in &mut items {
            item.room.retain(|c| !c.is_control());
            item.subject.retain(|c| !c.is_control());
            item.owner.retain(|c| !c.is_control());
            item.body.retain(|c| !c.is_control() || c == '\n');
        }
        if let Some(previous) = previous.filter(|p| p.tag == tag && p.items == items) {
            return Ok(previous.clone());
        }
        let mut ids = HashMap::with_capacity(items.len());
        for (i, item) in items.iter().enumerate() {
            if ids.insert(item.id, i).is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "inbox entries require unique IDs",
                )
                .into());
            }
        }
        Ok(Arc::new(Self { items, ids, tag }))
    }
}

#[derive(Debug, Clone)]
pub struct Board {
    pub(super) catalog: Arc<Catalog>,
    prefs: Arc<Preferences>,
    revision: DocumentRevision,
    pub offline: bool,
    pub next_cache: Option<DocumentRevision>,
    pub cache_error: Option<Arc<str>>,
}

pub const STAR: u64 = 0;
pub const ROOM: u64 = 1;
pub const SUBJECT: u64 = 2;
pub const OWNER: u64 = 3;
pub const REPLIES: u64 = 4;
pub const PREVIEW: u64 = 5;

impl Board {
    pub fn save(mut self) -> Result<Self, DataError> {
        self.revision = self.revision.save(self.prefs.as_ref())?;
        Ok(self)
    }

    pub fn toggle(&mut self, id: u64) {
        let starred = &mut Arc::make_mut(&mut self.prefs).starred;
        if !starred.remove(&id) {
            starred.insert(id);
        }
    }
    pub(super) fn same_stars(&self, other: &Self) -> bool {
        self.prefs.starred == other.prefs.starred
    }
    pub fn is_starred(&self, id: u64) -> bool {
        self.prefs.starred.contains(&id)
    }
    pub fn note(&self, id: u64) -> &str {
        self.prefs.notes.get(&id).map_or("", String::as_str)
    }
    pub fn set_note(&mut self, id: u64, text: &str) {
        let notes = &mut Arc::make_mut(&mut self.prefs).notes;
        if text.trim().is_empty() {
            notes.remove(&id);
        } else {
            notes.insert(id, text.to_owned());
        }
    }
    pub fn subject(&self, id: u64) -> &str {
        self.row_index(id)
            .map_or("", |i| self.catalog.items[i].subject.as_str())
    }
    pub fn body(&self, id: u64) -> &str {
        self.row_index(id)
            .map_or("", |i| self.catalog.items[i].body.as_str())
    }
    pub fn room(&self, id: u64) -> &str {
        self.row_index(id)
            .map_or("", |i| self.catalog.items[i].room.as_str())
    }
    pub fn saved_row(&self) -> Option<u64> {
        self.prefs.selected
    }
    pub fn remember(&mut self, id: u64) {
        Arc::make_mut(&mut self.prefs).selected = Some(id)
    }
    pub fn choices(&self) -> impl Iterator<Item = Choice<'static>> + '_ {
        self.catalog
            .items
            .iter()
            .map(|i| Choice::new(i.id, i.room.clone()).detail(i.subject.clone()))
    }
    pub fn schema(&self) -> TableModel {
        TableModel::new(
            self,
            [
                Column::new(STAR, "★", 2).pinned(rstui::widgets::Pin::Start),
                Column::new(ROOM, "CHANNEL", 15),
                Column::new(SUBJECT, "SUBJECT", 36),
                Column::new(PREVIEW, "MESSAGE PREVIEW", 64).visible(false),
                Column::new(OWNER, "OWNER", 10),
                Column::new(REPLIES, "REPLIES", 9),
            ],
        )
        .expect("distinct static IDs")
    }
}

impl CellSource for Board {
    fn row_count(&self) -> usize {
        self.catalog.items.len()
    }
    fn row_id(&self, index: usize) -> u64 {
        self.catalog.items[index].id
    }
    fn row_index(&self, id: u64) -> Option<usize> {
        self.catalog.ids.get(&id).copied()
    }
    fn cell(&self, row: usize, column: u64) -> CellValue<'_> {
        let issue = &self.catalog.items[row];
        match column {
            STAR => CellValue::Text(if self.is_starred(issue.id) {
                "★"
            } else {
                "·"
            }),
            ROOM => CellValue::Text(&issue.room),
            SUBJECT => CellValue::Text(&issue.subject),
            PREVIEW => CellValue::Text(issue.body.lines().next().unwrap_or_default()),
            OWNER => CellValue::Text(&issue.owner),
            REPLIES => CellValue::Integer(i64::from(issue.replies)),
            _ => CellValue::Empty,
        }
    }
    fn style(&self, row: usize, column: u64) -> Style {
        match column {
            STAR if self.is_starred(self.row_id(row)) => Style::new().fg(Color::Rgb(255, 195, 95)),
            ROOM => Style::new().fg(Color::Rgb(91, 213, 198)),
            OWNER | REPLIES | PREVIEW => Style::new().fg(Color::Rgb(153, 175, 202)),
            _ => Style::new(),
        }
    }
}
