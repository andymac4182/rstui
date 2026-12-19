//! Compile field dependencies once, then update the display order only on
//! edits to controlling fields. Data, dirty flags and IDs stay in place.
use super::{Condition, FieldKind, FormModel, SchemaError};

impl FormModel {
    pub(super) fn prepare_conditions(&mut self) -> Result<(), SchemaError> {
        let mut conditional = false;
        for i in 0..self.items.len() {
            let spec = &self.items[i].spec;
            let Some((id, condition)) = spec.condition else {
                continue;
            };
            let invalid = SchemaError::Dependency(spec.id);
            let Some(&source) = self.state.positions.get(&id) else {
                return Err(invalid);
            };
            let valid = match (&self.items[source].spec.kind, condition) {
                (FieldKind::Toggle, Condition::Toggle(_)) => true,
                (FieldKind::Choice(options), Condition::Choice(index)) => index < options.len(),
                _ => false,
            };
            // A single forward pass is enough for an arbitrarily deep tree,
            // including controllers on earlier steps that hide a whole page.
            if source >= i || !valid {
                return Err(invalid);
            }
            self.items[source].controls_visibility = true;
            self.items[i].controller = source;
            conditional = true;
        }
        if conditional {
            self.order = Some(Vec::with_capacity(self.items.len()));
            self.refresh_conditions();
        }
        Ok(())
    }

    pub(super) fn refresh_conditions(&mut self) {
        let Some(order) = &mut self.order else { return };
        order.clear();
        for (i, item) in self.items.iter().enumerate() {
            let active = item.spec.condition.is_none_or(|(_, condition)| {
                let source = item.controller;
                let input = &self.items[source];
                self.state.fields[source].active
                    && match condition {
                        Condition::Toggle(expected) => (input.edit.value() == "true") == expected,
                        Condition::Choice(index) => input.choice == Some(index),
                    }
            });
            let field = &mut self.state.fields[i];
            if field.active != active {
                if field.dirty {
                    self.state.dirty_active =
                        self.state.dirty_active - usize::from(field.active) + usize::from(active);
                }
                field.active = active;
                field.invalidate();
                field.touched = false;
                if self.state.links.contains_key(&item.spec.id) {
                    self.state.queue_dependents(i);
                }
            }
            if active {
                order.push(i);
            }
        }
        self.state.invalidate_queued();
        // A programmatic edit can close the section containing focus.
        // Move to its nearest remaining controller without validating a
        // hidden field or touching a new one.
        if let Some(mut i) = self.focused_index() {
            while !self.state.fields[i].active {
                i = self.items[i].controller;
            }
            self.step = self.items[i].spec.step;
            self.state.focus = Some(self.items[i].spec.id);
        }
    }

    /// Whether a field participates in the form, including on another
    /// step. Unknown IDs and hidden fields return `false`.
    #[must_use]
    pub fn active(&self, id: u64) -> bool {
        self.state
            .field(id)
            .is_some_and(super::super::FieldMeta::active)
    }

    /// Active fields across all steps, before clipping to the viewport.
    #[must_use]
    pub fn active_count(&self) -> usize {
        self.order.as_ref().map_or(self.items.len(), Vec::len)
    }

    // Both mappings accept the end of the half-open range as a sentinel.
    pub(super) fn item_index(&self, position: usize) -> usize {
        self.order.as_ref().map_or(position, |order| {
            order.get(position).copied().unwrap_or(self.items.len())
        })
    }

    pub(super) fn position(&self, index: usize) -> usize {
        self.order
            .as_ref()
            .map_or(index, |order| order.partition_point(|&i| i < index))
    }
}
