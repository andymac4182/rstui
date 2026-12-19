//! Single-cell editing and validated rectangular paste. Input and clipboard
//! transport belong to the application. Edits always carry stable keys.

use super::{CellKey, CellSource, VirtualTable};
use rstui_core::TextEdit;
use std::{collections::HashSet, fmt, ops::Range};

/// A proposed replacement for one cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellEdit<'a> {
    /// Stable destination, independent of sorting, paging and hidden columns.
    pub key: CellKey,
    /// Decoded field. The model interprets the column's type.
    pub value: &'a str,
}

/// Application boundary for writes. Both [`TableEditor`] and
/// [`TablePaste`] submit exactly one batch after checking the source version.
pub trait EditableCells: CellSource {
    /// A read-only field, failed validation or transaction failure.
    type Error;
    /// Validate the whole batch before mutating any records. Apply all or
    /// none and bump [`CellSource::revision`] on success. Clone the iterator
    /// to validate and then write without collecting or cloning strings.
    fn apply(&mut self, edits: CellEdits<'_>) -> Result<(), Self::Error>;
}

/// A reusable iterator over a single draft or a staged paste.
#[derive(Debug, Clone)]
pub struct CellEdits<'a> {
    single: Option<CellEdit<'a>>,
    fields: std::slice::Iter<'a, (CellKey, Range<usize>)>,
    text: &'a str,
}

impl<'a> Iterator for CellEdits<'a> {
    type Item = CellEdit<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        if let Some(field) = self.single.take() {
            return Some(field);
        }
        let (key, range) = self.fields.next()?;
        Some(CellEdit {
            key: *key,
            value: &self.text[range.clone()],
        })
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.fields.len() + usize::from(self.single.is_some());
        (n, Some(n))
    }
}
impl ExactSizeIterator for CellEdits<'_> {}
impl std::iter::FusedIterator for CellEdits<'_> {}

/// A failed submit leaves the original draft or paste available.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError<E> {
    /// No draft or prepared paste.
    Inactive,
    /// Source count or revision changed. Start again against fresh data.
    Stale,
    /// The application's write handler rejected the change.
    Rejected(E),
}

impl<E: fmt::Display> fmt::Display for EditError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Inactive => f.write_str("no pending table edit"),
            Self::Stale => f.write_str("table data changed during editing"),
            Self::Rejected(error) => error.fmt(f),
        }
    }
}
impl<E: std::error::Error + 'static> std::error::Error for EditError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Rejected(error) => Some(error),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Version(usize, u64);
fn version(source: &dyn CellSource) -> Version {
    Version(source.row_count(), source.revision())
}

fn submit<S: EditableCells>(
    expected: Version,
    source: &mut S,
    edits: CellEdits<'_>,
) -> Result<(), EditError<S::Error>> {
    if version(source) != expected {
        return Err(EditError::Stale);
    }
    source.apply(edits).map_err(EditError::Rejected)
}

/// Reusable draft for an editable grid. Use [`TextEdit::edit_key`] for
/// ordinary editing and handle Enter and Escape in the reducer.
#[derive(Debug, Default, Clone)]
pub struct TableEditor {
    pending: Option<(CellKey, Version)>,
    draft: TextEdit,
}

impl TableEditor {
    /// Start at the current selection, resolving any merged-cell owner.
    /// A missing or stale selection leaves the previous draft alone.
    pub fn begin(&mut self, table: &VirtualTable<'_>) -> bool {
        let Some((row, col)) = table.model.active() else {
            return false;
        };
        if !(table.start..table.start + table.count).contains(&row) {
            return false;
        }
        let Some(key) = table.owner(row, col) else {
            return false;
        };
        let owner = table.layout.map_or(row, |l| l.owner(row, col).0);
        let Some(source_row) = table.model.source_row(owner) else {
            return false;
        };
        self.draft.clear();
        table
            .source
            .cell(source_row, key.column)
            .with_text(|s| self.draft.insert_str(s));
        self.pending = Some((key, version(table.source)));
        true
    }

    /// Stable destination, if active.
    #[must_use]
    pub fn key(&self) -> Option<CellKey> {
        self.pending.map(|p| p.0)
    }

    /// Read or update the active draft.
    pub fn draft_mut(&mut self) -> Option<&mut TextEdit> {
        self.pending.map(|_| &mut self.draft)
    }

    /// Borrow the current draft for previews or validation.
    #[must_use]
    pub fn draft(&self) -> Option<&TextEdit> {
        self.pending.map(|_| &self.draft)
    }

    /// Cancel editing and reuse the string allocation next time.
    pub fn cancel(&mut self) {
        self.pending = None;
        self.draft.clear();
    }

    /// Apply this draft and close on success. Reproject the table after a write.
    pub fn commit<S: EditableCells>(
        &mut self,
        source: &mut S,
    ) -> Result<CellKey, EditError<S::Error>> {
        let (key, original) = self.pending.ok_or(EditError::Inactive)?;
        let single = Some(CellEdit {
            key,
            value: self.draft.value(),
        });
        submit(
            original,
            source,
            CellEdits {
                single,
                fields: [].iter(),
                text: "",
            },
        )?;
        self.cancel();
        Ok(key)
    }
}

impl<'a> VirtualTable<'a> {
    /// Paint the draft in place of its cell. A stale draft stays in the
    /// editor for recovery and is never drawn over newer source data.
    #[must_use]
    pub fn editor(mut self, editor: &'a TableEditor) -> Self {
        self.editor = editor
            .pending
            .filter(|p| p.1 == version(self.source))
            .map(|(key, _)| (key, &editor.draft));
        self
    }
}

/// Structural validation errors. No application writes have occurred.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteError {
    /// The active cell is unavailable or the projection is stale.
    NoTarget,
    /// The rectangular paste extends past a displayed column or loaded row.
    Outside,
    /// Row lengths differ.
    Ragged,
    /// A quoted field is unfinished or followed by invalid text.
    Quoting,
    /// Multiple values would write the same cell, including a merged cell.
    Duplicate(CellKey),
    /// Application-supplied field or byte limit would be exceeded.
    Limit,
}

impl fmt::Display for PasteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoTarget => f.write_str("no active cell in the current table"),
            Self::Outside => f.write_str("paste extends beyond the table"),
            Self::Ragged => f.write_str("paste rows have different lengths"),
            Self::Quoting => f.write_str("malformed quoted field"),
            Self::Duplicate(key) => write!(
                f,
                "duplicate destination at row {}, column {}",
                key.row, key.column
            ),
            Self::Limit => f.write_str("paste exceeds the configured limit"),
        }
    }
}
impl std::error::Error for PasteError {}

/// Staging area for TSV with doubled quotes, embedded tabs and newlines,
/// CRLF and empty cells. No system clipboard access is required.
#[derive(Debug, Default)]
pub struct TablePaste {
    text: String,
    fields: Vec<(CellKey, Range<usize>)>,
    keys: HashSet<CellKey>,
    pending: Option<Version>,
}

impl TablePaste {
    /// Preallocate a reusable paste buffer. The limits on [`Self::stage`]
    /// remain independent of these initial capacities.
    #[must_use]
    pub fn with_capacity(cells: usize, bytes: usize) -> Self {
        Self {
            text: String::with_capacity(bytes),
            fields: Vec::with_capacity(cells),
            keys: HashSet::with_capacity(cells),
            pending: None,
        }
    }

    /// Decode at the active cell in display order, skipping hidden columns.
    /// Each call invalidates the previous batch even on error. A trailing
    /// record separator adds no row. Empty input clears one field.
    pub fn stage(
        &mut self,
        table: &VirtualTable<'_>,
        text: &str,
        max_cells: usize,
        max_bytes: usize,
    ) -> Result<usize, PasteError> {
        self.clear();
        if text.len() > max_bytes {
            return Err(PasteError::Limit);
        }
        let result = self.parse(table, text, max_cells);
        if result.is_err() {
            self.clear();
        }
        result
    }

    fn parse(
        &mut self,
        table: &VirtualTable<'_>,
        text: &str,
        limit: usize,
    ) -> Result<usize, PasteError> {
        let (mut row, first) = table.model.active().ok_or(PasteError::NoTarget)?;
        if !table.model.current(table.source) {
            return Err(PasteError::NoTarget);
        }
        let mut column = first;
        let mut width = None;
        let mut chars = text.chars().peekable();
        loop {
            if self.fields.len() >= limit {
                return Err(PasteError::Limit);
            }
            if row < table.start || row >= table.start + table.count {
                return Err(PasteError::Outside);
            }
            let key = table.owner(row, column).ok_or(PasteError::Outside)?;
            if !self.keys.insert(key) {
                return Err(PasteError::Duplicate(key));
            }
            let start = self.text.len();
            if chars.next_if_eq(&'"').is_some() {
                loop {
                    match chars.next() {
                        None => return Err(PasteError::Quoting),
                        Some('"') if chars.next_if_eq(&'"').is_none() => break,
                        Some(ch) => self.text.push(ch),
                    }
                }
            } else {
                while let Some(ch) = chars.next_if(|c| !matches!(c, '\t' | '\r' | '\n')) {
                    self.text.push(ch);
                }
            }
            self.fields.push((key, start..self.text.len()));
            let delim = chars.next();
            match delim {
                Some('\t') => {
                    column += 1;
                    continue;
                }
                Some('\r') => {
                    chars.next_if_eq(&'\n');
                }
                Some('\n') | None => {}
                Some(_) => return Err(PasteError::Quoting),
            }
            let size = column - first + 1;
            if width.replace(size).is_some_and(|n| n != size) {
                return Err(PasteError::Ragged);
            }
            if chars.peek().is_none() {
                break;
            }
            row += 1;
            column = first;
        }
        self.pending = Some(version(table.source));
        Ok(self.fields.len())
    }

    /// Preview or validate fields without applying them.
    pub fn edits(&self) -> CellEdits<'_> {
        CellEdits {
            single: None,
            fields: self.fields.iter(),
            text: &self.text,
        }
    }

    /// Apply all staged values together. Retain the batch on failure.
    pub fn commit<S: EditableCells>(
        &mut self,
        source: &mut S,
    ) -> Result<usize, EditError<S::Error>> {
        let original = self.pending.ok_or(EditError::Inactive)?;
        submit(original, source, self.edits())?;
        let n = self.fields.len();
        self.clear();
        Ok(n)
    }

    /// Cancel the batch and retain capacity.
    pub fn clear(&mut self) {
        self.text.clear();
        self.fields.clear();
        self.keys.clear();
        self.pending = None;
    }
}
