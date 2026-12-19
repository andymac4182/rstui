//! Save virtual table settings with the same adapters as application data.

use crate::widgets::{ColumnSetting, Columns, Pin, SortDirection, SortKey, TableModel};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Portable display preferences, keyed by stable IDs. This snapshot contains
/// column order, widths, visibility, pins and ordered sort keys. It excludes
/// row data, selections, search terms, predicates, and the schema itself.
///
/// Capture after the user changes a setting. On startup, restore against
/// the current schema before applying the query. New columns keep their
/// defaults and removed IDs are ignored.
///
/// ```
/// use rstui::prelude::*;
/// use rstui::widgets::{Pin, TableQuery};
/// # struct Tickets;
/// # impl CellSource for Tickets {
/// #     fn row_count(&self) -> usize { 1 }
/// #     fn cell(&self, _: usize, _: u64) -> CellValue<'_> { CellValue::Integer(8) }
/// # }
/// # let root = tempfile::tempdir()?;
/// # let path = root.path().join("table.json");
/// let file = JsonFile::new(path, 1);
/// let mut table = TableModel::new(&Tickets, [Column::new(7, "ID", 10)])?;
/// if let Some(saved) = file.load::<TableSettings>()? {
///     let sort = saved.restore(&mut table.columns);
///     table.project(&Tickets, TableQuery { sort: &sort, ..TableQuery::default() });
/// }
/// table.columns.pin(7, Pin::Start);
/// file.save(&TableSettings::capture(&table))?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableSettings {
    columns: Vec<SavedColumn>,
    sort: Vec<SavedSort>,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Edge {
    Start,
    None,
    End,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SavedColumn {
    id: u64,
    width: u16,
    pin: Edge,
    visible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SavedSort {
    column: u64,
    descending: bool,
    missing_last: bool,
}

impl TableSettings {
    /// Store the current column preferences and table sort keys.
    #[must_use]
    pub fn capture(model: &TableModel) -> Self {
        Self::from_columns(&model.columns, model.sort())
    }

    /// Capture columns and independent sort keys, for example when a server
    /// or grouped source orders the records outside the display model.
    #[must_use]
    pub fn from_columns(columns: &Columns, sort: &[SortKey]) -> Self {
        let mut state = Self::default();
        state.update(columns, sort);
        state
    }

    /// Refresh an existing snapshot, reusing allocated capacity.
    pub fn update(&mut self, columns: &Columns, sort: &[SortKey]) {
        self.columns.clear();
        self.columns
            .extend(columns.all().iter().map(|c| SavedColumn {
                id: c.id,
                width: c.width(),
                visible: c.is_visible(),
                pin: match c.pin() {
                    Pin::Start => Edge::Start,
                    Pin::None => Edge::None,
                    Pin::End => Edge::End,
                },
            }));
        self.sort.clear();
        self.sort.extend(sort.iter().map(|s| SavedSort {
            column: s.column,
            descending: s.direction == SortDirection::Descending,
            missing_last: s.missing_last,
        }));
    }

    /// Apply saved columns and return the surviving sort keys in priority
    /// order. The first saved setting and sort per ID win. Widths are
    /// clamped to the schema. Supply the returned keys to the next query.
    #[must_use]
    pub fn restore(&self, columns: &mut Columns) -> Vec<SortKey> {
        columns.restore(self.columns.iter().map(|c| ColumnSetting {
            id: c.id,
            width: c.width,
            visible: c.visible,
            pin: match c.pin {
                Edge::Start => Pin::Start,
                Edge::None => Pin::None,
                Edge::End => Pin::End,
            },
        }));
        let mut ids: HashSet<_> = columns.all().iter().map(|c| c.id).collect();
        self.sort
            .iter()
            .filter(|s| ids.remove(&s.column))
            .map(|s| SortKey {
                column: s.column,
                missing_last: s.missing_last,
                direction: if s.descending {
                    SortDirection::Descending
                } else {
                    SortDirection::Ascending
                },
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        data::{DataError, Document, JsonFile},
        widgets::Column,
    };

    fn roundtrip(doc: &Document) -> Result<(), DataError> {
        let mut cols = Columns::new([
            Column::new(3, "Removed", 10),
            Column::new(2, "Not persisted", 99).pinned(Pin::Start),
            Column::new(1, "User", 5).visible(false),
        ])
        .unwrap();
        let mut key = SortKey::new(1, SortDirection::Descending);
        key.missing_last = false;
        let mut state = TableSettings::from_columns(&cols, &[key]);
        cols.pin(2, Pin::End);
        state.update(
            &cols,
            &[
                SortKey::new(3, SortDirection::Ascending),
                key,
                SortKey::new(1, SortDirection::Ascending),
            ],
        );
        let (_, rev) = doc.load::<TableSettings>()?;
        rev.save(&state)?;
        let (actual, _) = doc.load::<TableSettings>()?;
        let actual = actual.unwrap();
        assert_eq!(actual, state);
        assert!(!crate::data::json::to_string(&actual)?.contains("Not persisted"));
        let mut next = Columns::new([
            Column::new(1, "Name", 12).limits(7, 20),
            Column::new(4, "New", 13),
            Column::new(2, "Updated", 8).limits(3, 16),
        ])
        .unwrap();
        assert_eq!(actual.restore(&mut next), [key]);
        assert_eq!(next.visible_ids(), [4, 2]);
        let saved = next.all();
        assert_eq!(
            (saved[0].id, saved[0].width(), saved[0].label.as_str()),
            (2, 16, "Updated")
        );
        assert_eq!((saved[1].id, saved[1].width()), (1, 7));
        assert_eq!(saved[2].width(), 13);
        next.reset_width(2);
        assert_eq!(next.all()[0].width(), 8);
        Ok(())
    }

    #[test]
    fn restore_saved_settings_after_schema_change() -> Result<(), DataError> {
        let root = tempfile::tempdir()?;
        roundtrip(&Document::json(JsonFile::new(
            root.path().join("view.json"),
            1,
        )))?;
        #[cfg(feature = "sqlite")]
        roundtrip(&Document::sqlite(
            root.path().join("views.db"),
            "users",
            "table",
            1,
        )?)?;
        Ok(())
    }
}
