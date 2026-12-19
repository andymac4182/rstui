use crate::{InspectorFields, InspectorPanel, InspectorRow};
use rstui_widgets::{CacheLookups, RenderStats};

fn record(stats: &RenderStats, index: usize) -> (&'static str, CacheLookups) {
    match index {
        0 => ("Markdown", stats.markdown),
        1 => ("Lines", stats.lines),
        _ => ("Diagrams", stats.diagrams),
    }
}

/// With `cache-stats`, pass [`rstui_widgets::RenderCache::current_stats`]
/// or [`rstui_widgets::RenderCache::stats`] directly to the inspector.
impl InspectorPanel for RenderStats {
    fn title(&self) -> &str {
        "Cache"
    }
    fn len(&self) -> usize {
        3
    }
    fn row(&self, index: usize, row: &mut InspectorRow<'_>) {
        let (name, counts) = record(self, index);
        row.write(name);
        if let Some(percent) = counts.hit_percent() {
            row.write(format_args!(
                "  {percent:.1}% hits  {} misses",
                counts.misses
            ));
        } else {
            row.write("  no lookups");
        }
    }
    fn details(&self, index: usize, fields: &mut InspectorFields<'_>) {
        let (name, counts) = record(self, index);
        fields.field("Layout", name);
        fields.field("Hits", counts.hits);
        fields.field("Misses", counts.misses);
        if let Some(percent) = counts.hit_percent() {
            fields.field("Hit rate", format_args!("{percent:.2}%"));
        }
        fields.field("Storage types", self.resources);
    }
}
