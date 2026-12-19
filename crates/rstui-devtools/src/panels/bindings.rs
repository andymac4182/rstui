use crate::{InspectorFields, InspectorPanel, InspectorRow};
use rstui_keymap::{Action, BindingInfo, Keymaps};

fn state(binding: &BindingInfo<'_>) -> &'static str {
    if binding.sequences.is_empty() {
        "disabled"
    } else if binding.in_scope {
        "eligible"
    } else {
        "inactive"
    }
}

/// Effective bindings in registration order. Includes the context and
/// configured alternatives. The only information about the keys currently
/// being typed is the length of a pending prefix. Call
/// [`crate::InspectorState::follow`] when changing keymap profiles.
impl InspectorPanel for Keymaps {
    fn title(&self) -> &str {
        "Bindings"
    }
    fn len(&self) -> usize {
        self.bindings().len()
    }
    fn row(&self, index: usize, row: &mut InspectorRow<'_>) {
        let Some(b) = self.binding(index) else {
            return;
        };
        row.write(format_args!("{}  {}  {}", b.action.id(), state(&b), b));
        if let Some(context) = b.context {
            row.write(format_args!("  [{context}]"));
        }
    }
    fn details(&self, index: usize, fields: &mut InspectorFields<'_>) {
        let Some(b) = self.binding(index) else {
            return;
        };
        fields.field("Profile", self.active_name());
        fields.field("Focus", self.context().unwrap_or("global"));
        fields.field("Scope", b.context.unwrap_or("global"));
        fields.field("Status", state(&b));
        fields.field("Action", b.action.id());
        if let Action::Goto(screen) = b.action {
            fields.field("Screen", screen);
        }
        fields.field("Shortcuts", b);
        fields.field("Alternatives", b.sequences.len());
        fields.field("Pending chords", self.pending_keys().len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::tests::draw;
    use rstui_keymap::{Capture, Keymap};

    #[test]
    fn disabled_scoped_and_unbound_entries_stay_visible_across_context_changes() {
        let map = Keymap::new("Test")
            .bound(Action::Quit, &["q"])
            .bound_in("editor", Action::Paste, &["ctrl+v", "ctrl+y"])
            .bound(Action::Palette, &["g p"]);
        let mut maps = Keymaps::from_maps(vec![map]);
        maps.register_context("editor", Capture::Text);
        maps.set_override(Action::Palette, "none");
        assert!(draw(&maps, 1).contains("edit.paste  inactive"));
        maps.set_context("editor");
        let text = draw(&maps, 1);
        assert!(text.contains("app.quit  inactive"));
        assert!(text.contains("edit.paste  eligible"));
        assert!(text.contains("app.palette  disabled"));
        assert!(text.contains(" / ") && text.contains("[editor]"));
        assert_eq!(maps.context(), Some("editor"));
    }
}
