//! Conventional locations for application files without extra dependencies.
//!
//! ```no_run
//! use rstui_data::{AppDir, JsonFile, Persisted};
//! let file = JsonFile::new(AppDir::State.path("example")?.join("session.json"), 1);
//! let session = Persisted::json(file, || 0_usize)?;
//! # Ok::<(), rstui_data::DataError>(())
//! ```

use std::{io, path::PathBuf};

/// Where a terminal application stores different kinds of user data.
/// Choose a separate directory for caches that can safely be discarded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppDir {
    /// User preferences.
    Config,
    /// Durable user data.
    Data,
    /// Restorable application state, such as recent files and scroll positions.
    State,
    /// Disposable copies of remote or computed data.
    Cache,
}

impl AppDir {
    /// Resolve the directory for one application name without creating it.
    ///
    /// An absolute `XDG_*_HOME` override takes precedence. Otherwise use
    /// `LOCALAPPDATA` (or `APPDATA` for configuration) when present,
    /// then `HOME/Library` on macOS or XDG defaults under `HOME` elsewhere.
    /// Names must be a single component. Supply explicit paths to the
    /// storage adapters instead for a custom root or portable deployment.
    pub fn path(self, app: &str) -> io::Result<PathBuf> {
        self.resolve(app, cfg!(target_os = "macos"), |key| {
            std::env::var_os(key).map(PathBuf::from)
        })
    }

    /// Resolve and create the directory, including missing parents.
    /// Call once at startup or on a worker, outside the render loop.
    pub fn ensure(self, app: &str) -> io::Result<PathBuf> {
        let path = self.path(app)?;
        std::fs::create_dir_all(&path)?;
        Ok(path)
    }

    fn resolve(
        self,
        app: &str,
        mac: bool,
        get: impl Fn(&str) -> Option<PathBuf>,
    ) -> io::Result<PathBuf> {
        if matches!(app, "" | "." | "..")
            || app.trim() != app
            || app.contains(['/', '\\', ':'])
            || app.chars().any(char::is_control)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected one application name",
            ));
        }
        let absolute = |name: &str| get(name).filter(|p| p.is_absolute());
        let (xdg, fallback, subdir) = match self {
            Self::Config => ("XDG_CONFIG_HOME", ".config", "config"),
            Self::Data => ("XDG_DATA_HOME", ".local/share", "data"),
            Self::State => ("XDG_STATE_HOME", ".local/state", ""),
            Self::Cache => ("XDG_CACHE_HOME", ".cache", "cache"),
        };
        if let Some(dir) = absolute(xdg) {
            return Ok(dir.join(app));
        }
        let nested = |root: PathBuf| {
            let dir = root.join(app);
            if subdir.is_empty() {
                dir
            } else {
                dir.join(subdir)
            }
        };
        if self == Self::Config {
            if let Some(dir) = absolute("APPDATA") {
                return Ok(nested(dir));
            }
        }
        if let Some(dir) = absolute("LOCALAPPDATA") {
            return Ok(nested(dir));
        }
        let home = absolute("HOME").ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "no application directory available, supply an explicit path",
            )
        })?;
        Ok(if !mac {
            home.join(fallback).join(app)
        } else if self == Self::Cache {
            home.join("Library/Caches").join(app)
        } else {
            nested(home.join("Library/Application Support"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use AppDir::*;

    #[test]
    fn locations_are_distinct_and_lookup_has_no_side_effects() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        let resolve = |d: AppDir, mac| {
            d.resolve("my.app", mac, |k| (k == "HOME").then(|| home.to_owned()))
                .unwrap()
        };
        assert_eq!(
            resolve(State, true),
            home.join("Library/Application Support/my.app")
        );
        assert_eq!(resolve(Cache, true), home.join("Library/Caches/my.app"));
        assert_eq!(resolve(Config, false), home.join(".config/my.app"));
        assert_eq!(resolve(Data, false), home.join(".local/share/my.app"));
        for mac in [false, true] {
            let mut dirs = std::collections::HashSet::new();
            for d in [Config, Data, State, Cache] {
                assert!(dirs.insert(resolve(d, mac)));
            }
        }
        assert_eq!(std::fs::read_dir(home).unwrap().count(), 0);
    }

    #[test]
    fn absolute_overrides_and_single_component_names() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let env = |k: &str| match k {
            "XDG_STATE_HOME" => Some(root.join("custom")),
            "XDG_CACHE_HOME" => Some("relative".into()),
            "LOCALAPPDATA" => Some(root.join("local")),
            "APPDATA" => Some(root.join("roaming")),
            _ => None,
        };
        assert_eq!(
            State.resolve("demo", true, env).unwrap(),
            root.join("custom/demo")
        );
        assert_eq!(
            Cache.resolve("demo", false, env).unwrap(),
            root.join("local/demo/cache")
        );
        assert_eq!(
            Config.resolve("demo", false, env).unwrap(),
            root.join("roaming/demo/config")
        );
        assert!(Config.resolve("demo", false, |_| None).is_err());
        for app in ["", ".", "..", "x/y", "x\\y", "/x", "C:x", "agent\n", "x\0y"] {
            assert!(State.resolve(app, false, env).is_err());
        }
    }
}
