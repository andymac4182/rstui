use crate::{InspectorFields, InspectorPanel, InspectorRow};
use rstui_core::{Color, Style};
use rstui_widgets::{AxisWindow, CellSource, FormState, TableModel};

/// Borrow row and column windows from any number of lists, tables or
/// grids. Row keys are indices in the slice. All ranges are half-open.
pub struct ViewportPanel<'a> {
    windows: &'a [(&'a str, AxisWindow<'a>)],
}

impl<'a> ViewportPanel<'a> {
    /// Supply the same windows used for painting and hit tests.
    #[must_use]
    pub fn new(windows: &'a [(&'a str, AxisWindow<'a>)]) -> Self {
        Self { windows }
    }
}

impl InspectorPanel for ViewportPanel<'_> {
    fn title(&self) -> &str {
        "Viewports"
    }
    fn len(&self) -> usize {
        self.windows.len()
    }
    fn row(&self, index: usize, row: &mut InspectorRow<'_>) {
        let (label, window) = self.windows[index];
        row.write(format_args!(
            "{label}  offset {}  body {}",
            window.offset(),
            window.body_extent()
        ));
    }
    fn details(&self, index: usize, fields: &mut InspectorFields<'_>) {
        let (label, window) = self.windows[index];
        fields.field("Axis", label);
        fields.field("Scrolled", window.offset());
        fields.field("Body cells", window.body_extent());
        for (name, band) in ["Leading", "Body", "Trailing"]
            .into_iter()
            .zip(window.bands())
        {
            fields.field(name, format_args!("{:?} items", band.items));
            fields.field("  Source", format_args!("{:?}", band.content));
            fields.field("  Screen", format_args!("{:?}", band.screen));
        }
    }
}

/// Source revision, projection, sort priority, column visibility and
/// selection. Does not read cell values or perform any projection work.
pub struct TablePanel<'a> {
    source: &'a dyn CellSource,
    model: &'a TableModel,
}

impl<'a> TablePanel<'a> {
    /// Compare a live source with its last projection.
    #[must_use]
    pub fn new(source: &'a dyn CellSource, model: &'a TableModel) -> Self {
        Self { source, model }
    }
}

impl InspectorPanel for TablePanel<'_> {
    fn title(&self) -> &str {
        "Table"
    }
    fn len(&self) -> usize {
        5
    }
    fn row(&self, index: usize, row: &mut InspectorRow<'_>) {
        let m = self.model;
        match index {
            0 => row.write(format_args!("Source  {} rows", self.source.row_count())),
            1 => {
                row.write(format_args!("Projection  {} rows", m.len()));
                if !m.current(self.source) {
                    row.styled(Style::new().fg(Color::Yellow), "  stale");
                }
            }
            2 => row.write(format_args!("Sort  {} keys", m.sort().len())),
            3 => row.write(format_args!(
                "Columns  {}/{} visible",
                m.columns.visible_ids().len(),
                m.columns.all().len()
            )),
            _ => row.write(format_args!("Selection  {} rows", m.selected_rows().len())),
        }
    }
    fn details(&self, index: usize, fields: &mut InspectorFields<'_>) {
        let m = self.model;
        match index {
            0 | 1 => {
                fields.field("Revision", self.source.revision());
                fields.field("Current", m.current(self.source));
                fields.field("Input rows", self.source.row_count());
                fields.field("Output rows", m.len());
                fields.field("Implicit order", m.order_is_implicit());
            }
            2 => {
                fields.field("Sort keys", m.sort().len());
                for (i, key) in m.sort().iter().enumerate() {
                    let blanks = if key.missing_last { "last" } else { "first" };
                    fields.field(
                        "Priority",
                        format_args!(
                            "{}  #{} {:?}  blanks {blanks}",
                            i + 1,
                            key.column,
                            key.direction
                        ),
                    );
                }
            }
            3 => {
                let visible = m.columns.visible_ids();
                fields.field("Columns", m.columns.all().len());
                fields.field("Visible", visible.len());
                fields.field("Hidden", m.columns.all().len() - visible.len());
                if let Some(id) = visible.first() {
                    fields.field("First ID", id);
                    fields.field("Last ID", visible[visible.len() - 1]);
                }
            }
            _ => {
                fields.field("Selected rows", m.selected_rows().len());
                if let Some(range) = m.selection() {
                    fields.field("Anchor row", range.anchor.row);
                    fields.field("Anchor column", range.anchor.column);
                    fields.field("Active row", range.active.row);
                    fields.field("Active column", range.active.column);
                    if let Some((row, column)) = m.active() {
                        fields.field("Position", format_args!("{row}, {column}"));
                    }
                }
            }
        }
    }
}

/// Stable field IDs, focus and validation status. No form values are
/// accessible. Names and error text are hidden by default as either may
/// include user input.
pub struct FormPanel<'a> {
    form: &'a FormState,
    labels: bool,
    errors: bool,
}

impl<'a> FormPanel<'a> {
    /// Inspect metadata without printing any application-supplied strings.
    #[must_use]
    pub fn new(form: &'a FormState) -> Self {
        Self {
            form,
            labels: false,
            errors: false,
        }
    }
    /// Show field labels when safe to do so.
    #[must_use]
    pub fn show_labels(mut self, show: bool) -> Self {
        self.labels = show;
        self
    }
    /// Include field and submission error text in the detail pane.
    #[must_use]
    pub fn show_errors(mut self, show: bool) -> Self {
        self.errors = show;
        self
    }
}

impl InspectorPanel for FormPanel<'_> {
    fn title(&self) -> &str {
        "Form"
    }
    fn len(&self) -> usize {
        self.form.fields().len()
    }
    fn key(&self, index: usize) -> u64 {
        self.form.fields()[index].id()
    }
    fn locate(&self, key: u64) -> Option<usize> {
        self.form.position(key)
    }
    fn row(&self, index: usize, row: &mut InspectorRow<'_>) {
        let f = &self.form.fields()[index];
        let marker = if self.form.focused() == Some(f.id()) {
            ">"
        } else {
            " "
        };
        row.write(format_args!("{marker}#{} ", f.id()));
        let (color, status) = if !f.active() {
            (Color::DarkGray, "hidden")
        } else if f.validating() {
            (Color::Cyan, "checking")
        } else if f.error().is_some() {
            (Color::Red, "invalid")
        } else if f.needs_validation() {
            (Color::Yellow, "pending")
        } else if f.dirty() {
            (Color::Yellow, "edited")
        } else {
            (Color::DarkGray, "clean")
        };
        row.styled(Style::new().fg(color), status);
        if self.labels {
            row.write(format_args!("  {}", f.label()));
        }
    }
    fn details(&self, index: usize, fields: &mut InspectorFields<'_>) {
        let f = &self.form.fields()[index];
        fields.field("Field ID", f.id());
        if self.labels {
            fields.field("Label", f.label());
        }
        if let Some(group) = f.group() {
            fields.field("Group", group);
        }
        fields.field("Focused", self.form.focused() == Some(f.id()));
        fields.field("Active", f.active());
        fields.field("Touched", f.touched());
        fields.field("Dirty", f.dirty());
        fields.field("Validating", f.validating());
        fields.field("Needs check", f.needs_validation());
        fields.field("Has error", f.error().is_some());
        fields.field("Submitting", self.form.submitting());
        fields.field("Submit failed", self.form.submit_error().is_some());
        if self.errors {
            if let Some(error) = f.error() {
                fields.field("Error", error);
            }
            if let Some(error) = self.form.submit_error() {
                fields.field("Submit error", error);
            }
        }
    }
}
