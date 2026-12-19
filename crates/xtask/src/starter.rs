//! Start a local app from the same examples that run in Cargo's test suite.
//! Keep xtask dependency-free and never modify an existing project.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::ExitCode,
};

const USAGE: &str = "cargo xtask new DIR [tally|settings|inbox|history|traffic]";

pub(super) fn run(root: &Path, args: &[String]) -> ExitCode {
    let (target, template) = match args {
        [dir] => (dir, "tally"),
        [dir, kind] => (dir, kind.as_str()),
        _ => {
            eprintln!("Usage: {USAGE}");
            return ExitCode::from(2);
        }
    };
    match create(root, Path::new(target), template) {
        Ok(()) => {
            println!("Created {template} app in {target}. Run `cargo run --release` there.");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("xtask new: {target}: {err}");
            ExitCode::FAILURE
        }
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

// Both inputs are absolute, canonical paths. Preserve sibling relationships
// when the user moves the pair of projects together.
fn dependency_dir(from: &Path, to: &Path) -> PathBuf {
    let common = from
        .components()
        .zip(to.components())
        .take_while(|(a, b)| a == b)
        .count();
    if common == 0 {
        return to.to_owned();
    }
    let mut relative = PathBuf::new();
    for _ in from.components().skip(common) {
        relative.push("..");
    }
    relative.extend(to.components().skip(common));
    relative
}

fn create(root: &Path, dir: &Path, template: &str) -> io::Result<()> {
    let instructions = match template {
        "tally" => "Press + or - to edit the counter. Press q to save and quit.",
        "settings" => {
            "Edit the channel and press Enter for the next step. Use Tab and Shift-Tab to change focus. Press Enter to save, F2 to reset or Esc to quit."
        }
        "inbox" => {
            "Press g to jump to a channel, Space to star it and n to edit a note. Press q to quit.\nUse `cargo run --release --features sqlite -- --sqlite` for a SQLite state file."
        }
        "traffic" => {
            "Use arrows to move, Enter to fold a region or team, +/- to resize, s to sort, p to pin and q to save the layout and quit."
        }
        "history" => {
            "Use Left and Right to switch channels and [ or ] to page. Press Enter to write a message and q to quit."
        }
        _ => return Err(invalid(USAGE)),
    };
    let name = dir.file_name().and_then(|s| s.to_str()).unwrap_or_default();
    if !name.starts_with(|c: char| c.is_ascii_alphabetic())
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        || matches!(
            name,
            "rstui" | "build" | "deps" | "examples" | "incremental"
        )
    {
        return Err(invalid(
            "choose an app name starting with a letter and containing letters, digits, hyphens or underscores. Avoid reserved names.",
        ));
    }
    let library = root.join("crates/rstui").canonicalize()?;
    let parent = dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let path = dependency_dir(&parent.canonicalize()?.join(name), &library);
    let path = path
        .to_str()
        .filter(|p| !p.chars().any(char::is_control))
        .ok_or_else(|| invalid("dependency path must be printable UTF-8"))?
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    let msrv = if template == "history" {
        "1.89"
    } else {
        env!("CARGO_PKG_RUST_VERSION")
    };
    let mut manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"{msrv}\"\npublish = false\n\n[workspace]\n\n[dependencies]\nrstui = {{ path = \"{path}\""
    );
    if template == "history" {
        manifest.push_str(", features = [\"sqlite\"]");
    }
    manifest.push_str(" }\n");
    if template != "tally" {
        manifest.push_str("serde = { version = \"1\", features = [\"derive\"] }\n");
    }
    if matches!(template, "tally" | "settings" | "traffic") {
        manifest.push_str("\n[dev-dependencies]\n");
    }
    manifest.push_str("tempfile = \"3.27\"\n");
    if template == "inbox" {
        manifest.push_str("\n[features]\nhttp = [\"rstui/http\"]\nsqlite = [\"rstui/sqlite\"]\n");
    }
    // Read every source before claiming the new directory, so a missing
    // checkout file cannot leave a partially generated project.
    let examples = library.join("examples");
    let mut files = Vec::new();
    if matches!(template, "tally" | "settings") {
        files.push((
            "main.rs".into(),
            fs::read(examples.join(format!("{template}.rs")))?,
        ));
    } else {
        for entry in fs::read_dir(examples.join(template))? {
            let entry = entry?;
            if entry.file_type()?.is_file() && entry.path().extension().is_some_and(|e| e == "rs") {
                files.push((entry.file_name(), fs::read(entry.path())?));
            }
        }
        if !files.iter().any(|(name, _)| name == "main.rs") {
            return Err(invalid("missing example main.rs"));
        }
    }
    let readme = format!(
        "# {name}\n\nRun `cargo run --release` in a terminal. Run `cargo test` to test without a terminal.\n\n{instructions}\n\nState lives in the `{name}` app directory. See `AppDir::State` in the source.\nThe local rstui dependency points to the checkout used to create this app.\n"
    );
    fs::create_dir(dir)?;
    let src = dir.join("src");
    fs::create_dir(&src)?;
    for (file, content) in files {
        fs::write(src.join(file), content)?;
    }
    fs::write(dir.join(".gitignore"), "/target\n")?;
    fs::write(dir.join("README.md"), readme)?;
    fs::write(dir.join("Cargo.toml"), manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sibling_project_uses_a_relative_dependency() {
        let dir = std::env::current_dir().unwrap();
        assert_eq!(
            dependency_dir(&dir.join("my-app"), &dir.join("rstui/crates/rstui")),
            Path::new("../rstui/crates/rstui")
        );
    }

    #[test]
    fn every_template_copies_its_sources_tests_and_minimum_rust_version() {
        let root = crate::workspace_root();
        let temp = std::env::temp_dir().join(format!("rstui-starters-{}", std::process::id()));
        fs::create_dir(&temp).unwrap();
        for kind in ["tally", "settings", "inbox", "history", "traffic"] {
            let target = temp.join(kind);
            create(&root, &target, kind).unwrap();
            let manifest = fs::read_to_string(target.join("Cargo.toml")).unwrap();
            let expected = if kind == "history" {
                "1.89"
            } else {
                env!("CARGO_PKG_RUST_VERSION")
            };
            assert!(manifest.contains(&format!("rust-version = \"{expected}\"")));
            assert!(manifest.contains("rstui = { path = "));
            assert!(target.join("src/main.rs").is_file());
            assert!(target.join("README.md").is_file());
            if !matches!(kind, "tally" | "settings") {
                assert!(target.join("src/tests.rs").is_file());
            }
        }
        fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn rejects_existing_targets_and_invalid_input() {
        let root = crate::workspace_root();
        assert_eq!(
            create(&root, &root.join("crates"), "history")
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        for (dir, template) in [
            ("bad name", "tally"),
            ("app", "../examples"),
            ("rstui", "inbox"),
        ] {
            assert_eq!(
                create(&root, &root.join(dir), template).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
    }
}
