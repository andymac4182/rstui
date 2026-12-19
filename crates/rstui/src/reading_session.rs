//! A portable Markdown document and a source-relative bookmark.

use crate::widgets::{DocumentCursor, DocumentPosition, DocumentTask, Markdown, MarkdownDocument};
use serde::{Deserialize, Serialize};

/// A serializable reading session. Persist the original Markdown once and
/// rebuild the display index for the reader's width and theme. Generated
/// lines, terminal escape sequences and jump history are excluded. The
/// snapshot includes the entire source, which may contain private data.
///
/// ```
/// use rstui::prelude::*;
/// # let dir = tempfile::tempdir()?;
/// let file = JsonFile::new(dir.path().join("notes.json"), 1);
/// let mut session = ReadingSession::new("# Index\n\n## Notes");
/// let doc = session.prepare(80);
/// let mut cursor = session.cursor();
/// assert!(cursor.follow(&doc, "#notes"));
/// session.remember(&cursor);
/// file.save(&session)?;
/// let saved = file.load::<ReadingSession>()?.unwrap();
/// let narrow = saved.prepare(20);
/// assert_eq!(saved.cursor().row(&narrow), narrow.anchor("notes").unwrap());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadingSession {
    markdown: String,
    #[serde(default)]
    byte: usize,
    #[serde(default)]
    offset: usize,
}
impl ReadingSession {
    /// Begin at the first row of this document.
    #[must_use]
    pub fn new(source: impl Into<String>) -> Self {
        Self {
            markdown: source.into(),
            ..Self::default()
        }
    }
    /// Recover the exact input, including metadata, references and newlines.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.markdown
    }
    /// Lay out using the default theme. For custom themes, construct
    /// [`Markdown`] from [`Self::source`] and call [`Markdown::prepare`].
    #[must_use]
    pub fn prepare(&self, width: u16) -> MarkdownDocument {
        Markdown::new(&*self.markdown).prepare(width)
    }
    /// Restore a cursor with empty history. Bad offsets clamp when read.
    #[must_use]
    pub fn cursor(&self) -> DocumentCursor {
        let mut cursor = DocumentCursor::default();
        cursor.restore(DocumentPosition {
            byte: self.byte,
            offset: self.offset,
        });
        cursor
    }
    /// Toggle a task from this source revision and signal when the layout
    /// needs rebuilding. The edit preserves all source byte offsets.
    pub fn toggle_task(&mut self, task: DocumentTask) -> bool {
        task.toggle(&mut self.markdown)
    }
    /// Record the reader's position with no copying of source or layout.
    pub fn remember(&mut self, cursor: &DocumentCursor) {
        let at = cursor.position();
        self.byte = at.byte;
        self.offset = at.offset;
    }
}
