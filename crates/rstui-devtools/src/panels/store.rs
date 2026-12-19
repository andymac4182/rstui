//! Inspect the revisions consumed by subscriptions, selectors and derived views.
use crate::{InspectorFields, InspectorPanel, InspectorRow};
use rstui_data::{Revision, SourceChange, Subscription};

/// Compare a consumer's inputs with current revisions in the same order.
/// This adapter only borrows metadata. It never reads application values,
/// evaluates projections or consumes notifications.
///
/// ```
/// use rstui_data::{Store,Subscription};
/// use rstui_devtools::panels::StorePanel;
/// let mut count=Store::new(0);
/// let watch=Subscription::from_current([count.revision()]);
/// count.set(1);
/// let current=[count.revision()];
/// let panel=StorePanel::new(&["Results"],&current,&watch);
/// assert!(watch.pending(&current));
/// ```
pub struct StorePanel<'a, const N: usize = 1> {
    labels: &'a [&'a str; N],
    current: &'a [Revision; N],
    observer: &'a Subscription<N>,
}
impl<'a, const N: usize> StorePanel<'a, N> {
    /// Use the subscription directly or pass `selector.inputs()` or
    /// `derived.inputs()`. Only include labels safe to show in diagnostics.
    #[must_use]
    pub fn new(
        labels: &'a [&'a str; N],
        current: &'a [Revision; N],
        observer: &'a Subscription<N>,
    ) -> Self {
        Self {
            labels,
            current,
            observer,
        }
    }
    fn status(&self, i: usize) -> (&'static str, Option<usize>) {
        if self.observer.observed().is_none() {
            return ("unobserved", None);
        }
        match self
            .observer
            .change(i, &self.current[i])
            .expect("panel row")
        {
            SourceChange::Replaced => ("replaced", None),
            SourceChange::Updated(n) => ("pending", Some(n)),
            SourceChange::Unchanged => ("current", Some(0)),
        }
    }
}
impl<const N: usize> InspectorPanel for StorePanel<'_, N> {
    fn title(&self) -> &str {
        "Stores"
    }
    fn len(&self) -> usize {
        N
    }
    fn row(&self, i: usize, row: &mut InspectorRow<'_>) {
        let (status, changes) = self.status(i);
        row.write(format_args!("{}  {status}", self.labels[i]));
        if let Some(n) = changes.filter(|n| *n != 0) {
            row.write(format_args!("  +{n}"));
        }
    }
    fn details(&self, i: usize, fields: &mut InspectorFields<'_>) {
        let (status, changes) = self.status(i);
        fields.field("Source", self.labels[i]);
        fields.field("State", status);
        fields.field("Slot", i);
        fields.field("Generation", self.current[i].generation());
        if let Some(previous) = self.observer.observed() {
            fields.field("Observed", previous[i].generation());
        }
        if let Some(changes) = changes {
            fields.field("Edits", changes);
        }
    }
}
