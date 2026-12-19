//! Stable shortcut profiles in the same documents used for application settings.

use crate::keymap::{Action, Keymaps};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fmt};

/// User-owned keymap choice and overrides. Named contexts and action IDs
/// survive restarts. Captures neither default bindings nor pending chords.
///
/// ```
/// use rstui::prelude::*;
/// # let dir=tempfile::tempdir()?;
/// let file=JsonFile::new(dir.path().join("shortcuts.json"),1);
/// let mut maps=Keymaps::new();
/// maps.set_override(Action::Help,"f6,g h");
/// file.save(&ShortcutSettings::capture(&maps))?;
/// let mut restored=Keymaps::new();
/// if let Some(settings)=file.load::<ShortcutSettings>()? {
///     settings.restore(&mut restored)?;
/// }
/// assert_eq!(restored.override_for(None,Action::Help),Some("f6,g h"));
/// # Ok::<(),Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutSettings {
    profile: String,
    overrides: Vec<SavedBinding>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SavedBinding {
    action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    screen: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    context: Option<String>,
    keys: String,
}

/// The entire restore is rejected if any action or key is unavailable.
/// Register application actions and contexts before restoring settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutSettingsError {
    /// Profile missing in this application.
    Profile,
    /// Missing or ambiguous action, context or sequence at this zero-based index.
    InvalidBinding(usize),
}
impl fmt::Display for ShortcutSettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Profile => f.write_str("unknown shortcut profile"),
            Self::InvalidBinding(i) => write!(f, "invalid shortcut binding at index {i}"),
        }
    }
}
impl std::error::Error for ShortcutSettingsError {}

impl ShortcutSettings {
    /// Save the selected map and all customized bindings, including
    /// those hidden by the currently active context.
    #[must_use]
    pub fn capture(maps: &Keymaps) -> Self {
        let bindings = maps
            .overrides()
            .map(|(a, s)| (None, a, s))
            .chain(maps.scoped_overrides().map(|(c, a, s)| (Some(c), a, s)));
        let overrides = bindings
            .map(|(ctx, action, keys)| SavedBinding {
                action: action.id().into(),
                screen: if let Action::Goto(n) = action {
                    Some(n)
                } else {
                    None
                },
                context: ctx.map(str::to_owned),
                keys: keys.into(),
            })
            .collect();
        Self {
            profile: maps.active_name().into(),
            overrides,
        }
    }
    /// Replace profile and overrides together, preserving the application's
    /// registered scopes. Resolve custom IDs against this app's keymap.
    /// An invalid binding leaves the original keymap intact.
    pub fn restore(&self, maps: &mut Keymaps) -> Result<(), ShortcutSettingsError> {
        let mut next = maps.clone();
        if !next.set_active(&self.profile) {
            return Err(ShortcutSettingsError::Profile);
        }
        next.clear_overrides();
        let mut seen = HashSet::new();
        for (index, b) in self.overrides.iter().enumerate() {
            let invalid = ShortcutSettingsError::InvalidBinding(index);
            let action = match (b.action.as_str(), b.screen) {
                ("app.goto", Some(n)) => Action::Goto(n),
                (id, None) => next.action_for_id(id).ok_or(invalid)?,
                _ => return Err(invalid),
            };
            if !seen.insert((b.context.as_deref(), action)) || !next.supports_override(&b.keys) {
                return Err(invalid);
            }
            if let Some(context) = &b.context {
                if !next.set_override_in(context, action, &b.keys) {
                    return Err(invalid);
                }
            } else {
                next.set_override(action, &b.keys);
            }
        }
        // Compile once at restore time so a first view or dispatch is cheap.
        let _ = next.effective_ref();
        *maps = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::{JsonFile, KeyEvent};

    fn keymaps() -> Keymaps {
        let mut m = Keymaps::new();
        let a = Action::Custom("tasks.complete");
        m.bind(a, "ctrl+e");
        m.bind_in("editor", a, "ctrl+t");
        m
    }
    #[test]
    fn scoped_and_numbered_bindings_survive_a_restart_and_restore_is_atomic() {
        let path = tempfile::tempdir().unwrap();
        let file = JsonFile::new(path.path().join("shortcuts.json"), 1);
        let mut m = keymaps();
        m.set_active("Vim");
        m.set_override(Action::Goto(3), "f8");
        m.set_override(Action::Custom("tasks.complete"), "f9");
        assert!(m.set_override_in("editor", Action::Custom("tasks.complete"), "g a"));
        file.save(&ShortcutSettings::capture(&m)).unwrap();
        let mut settings = file.load::<ShortcutSettings>().unwrap().unwrap();
        let mut restored = keymaps();
        settings.restore(&mut restored).unwrap();
        assert_eq!(ShortcutSettings::capture(&restored), settings);
        assert_eq!(restored.resolve(&KeyEvent::char('3'), 0), None);
        restored.set_context("editor");
        restored.resolve(&KeyEvent::char('g'), 0);
        assert_eq!(
            restored.resolve(&KeyEvent::char('a'), 0),
            Some(Action::Custom("tasks.complete"))
        );
        let before = ShortcutSettings::capture(&restored);
        settings.profile = "Leader".into();
        settings.overrides[2].keys = "ctrl+o,badbad".into();
        assert_eq!(
            settings.restore(&mut restored),
            Err(ShortcutSettingsError::InvalidBinding(2))
        );
        assert_eq!(ShortcutSettings::capture(&restored), before);
        settings.overrides[2] = settings.overrides[0].clone();
        assert!(settings.restore(&mut restored).is_err());
        assert_eq!(ShortcutSettings::capture(&restored), before);
    }
}
