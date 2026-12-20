//! Start a local app from the same examples that run in Cargo's test suite.
//! Keep xtask dependency-free and never modify an existing project.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::ExitCode,
};

const USAGE: &str = "cargo xtask new DIR [TEMPLATE]\n       cargo xtask new --list";

// Directory names, summaries for --list, and notes for each generated README.
const TEMPLATES: &[(&str, &str, &str)] = &[
    (
        "tally",
        "A counter with a JSON state file",
        "Press + or - to edit the counter. Press q to save and quit.",
    ),
    (
        "settings",
        "A two-step settings form with background saves",
        "Edit the channel and press Enter for the next step. Use Tab and Shift-Tab to change focus. Press Enter to save, F2 to reset or Esc to quit.",
    ),
    (
        "questionnaire",
        "JSON Schema editor with reviewed answers",
        "Press Tab to switch fields and Enter to review. Confirm with y or return to editing with n. By default, confirmed answers go to standard output. Pass `--answers answers.json` after `--` to reopen and save them. For SQLite, use `cargo run --release --features sqlite -- --sqlite answers.sqlite`.",
    ),
    (
        "inbox",
        "Offline inbox, virtual table and optimistic writes",
        "Press g to jump to a channel, Space to star it and n to edit a note. Press q to quit.\nUse `cargo run --release --features sqlite -- --sqlite` for a SQLite state file.",
    ),
    (
        "history",
        "A paged message history backed by SQLite",
        "Use Left and Right to switch channels and [ or ] to page. Press Enter to write a message and q to quit.",
    ),
    (
        "chat",
        "Simulated live chat with 10,000 channels and pinned panes",
        "Press / to search, Enter to open a channel or compose, p to pin, Space to pause and q to quit. Click a room to open it. At 180 columns or wider, drag a room into the right half of the conversation area to pin it. The feed is generated locally. Use `cargo run --release --features async -- --inbox` to receive each post from a background worker.\n\nRun `RSTUI_BENCH_SIZE=400x120 cargo run --release -- --check` for the headless performance check. Append `--hot` for one busy room or `--split` for two visible rooms. Use `--soak` in place of `--check` to verify five million deliveries and all retained message IDs. Run `--check --pin` to replay pointer gestures during delivery or `--check --pin-hot` to drag over a scrolling conversation. The example uses the checkout's rstui-devtools allocator to count allocations.",
    ),
    (
        "routes",
        "Channel links, history, draft guards and a query cache",
        "Use 1, 2 and 3 to switch rooms, b and f for history, e to edit and q to quit. Try `cargo run --release -- --cache rooms.json` to keep committed history across runs. Drafts stay in memory.",
    ),
    (
        "sync",
        "Offline votes with a durable queue and conflict review",
        "Use 1, 2 or 3 to vote, o to switch connectivity and q to quit. The local simulation writes to `votes` by default. To isolate a session pass another directory after `--`.",
    ),
    (
        "queries",
        "Dependent and parallel file loads with retry",
        "Pass a Cargo project directory after `--`. The default is the current directory. Press r to refresh and q to quit.",
    ),
    (
        "pacer",
        "Three debounced searches with cancellation",
        "Type a search, use Tab to switch, Enter to run immediately, F2 to pause work and Esc to quit.",
    ),
    (
        "traffic",
        "A grouped 10,000-row report with saved column layouts",
        "Use arrows to move, Enter to fold a region or team, +/- to resize, s to sort, p to pin and q to save the layout and quit.",
    ),
    (
        "live",
        "A bounded, asynchronous build stream with scrollback",
        "The local producer sends batches of 100 records every 10 ms. Press Space to pause or resume, scroll with the arrows or mouse, press End to follow again and q to quit. Replace `produce` with your data source. The UI retains the latest 65,536 records.",
    ),
    (
        "activity",
        "Filter a billion generated events with a date and time range",
        "Use f to edit dates, Enter to apply, Esc to leave the filter, h for one hour, r to reset and q to quit.",
    ),
    (
        "telemetry",
        "A live chart and linked virtual table",
        "Use arrows to inspect samples, p to pause and q to quit. The readings are generated locally.",
    ),
    (
        "network",
        "A draggable graph of service dependencies",
        "Drag nodes to pin them. Press v for nearest-site regions, Space to pause or resume, r to restart and q to quit.",
    ),
    (
        "reader",
        "Markdown reader with links and saved sessions",
        "Run `cargo run --release -- README.md` to open this file. Use [ and ] to jump, Tab and Enter for links, Left and Right for history and q to quit. Use `--session FILE` for a persistent session.",
    ),
    (
        "shortcuts",
        "Shortcut recording, profiles and saved preferences",
        "Select a shortcut and press Enter to record. Press Enter again to accept and Esc to leave. Pass a JSON file after `--` to choose where to save the preferences.",
    ),
    (
        "data_flow",
        "Headless stream, projection and persistence example",
        "Runs one million changes against a local model with temporary storage, verifies replay and exits.",
    ),
    (
        "replay_list",
        "Headless replay against a reference list",
        "Run `cargo run --release -- 42 2000` to select a seed and step count. The program compares input and output against a reference implementation.",
    ),
];

pub(super) fn run(root: &Path, args: &[String]) -> ExitCode {
    let (target, template) = match args {
        [flag] if flag == "--list" => {
            for &(name, summary, _) in TEMPLATES {
                println!("{name:14} {summary}");
            }
            return ExitCode::SUCCESS;
        }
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

fn dependency_path(from: &Path, to: &Path) -> io::Result<String> {
    let path = dependency_dir(from, &to.canonicalize()?);
    Ok(path
        .to_str()
        .filter(|p| !p.chars().any(char::is_control))
        .ok_or_else(|| invalid("dependency path must be printable UTF-8"))?
        .replace('\\', "\\\\")
        .replace('"', "\\\""))
}

fn manifest(root: &Path, dir: &Path, name: &str, template: &str) -> io::Result<String> {
    let deps = root.join("crates");
    let path = dependency_path(dir, &deps.join("rstui"))?;
    let msrv = if template == "history" {
        "1.89"
    } else {
        env!("CARGO_PKG_RUST_VERSION")
    };
    let mut cargo = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"{msrv}\"\npublish = false\n\n[workspace]\n\n[dependencies]\nrstui = {{ path = \"{path}\""
    );
    if template == "history" {
        cargo.push_str(", features = [\"sqlite\"]");
    }
    if template == "live" {
        cargo.push_str(", features = [\"async\"]");
    }
    cargo.push_str(" }\n");
    if template == "live" {
        cargo.push_str("tokio = { version = \"1\", default-features = false, features = [\"rt\", \"macros\", \"time\", \"sync\"] }\n");
    }
    const ASYNC_RUNTIME: &str = "tokio = { version = \"1\", optional = true, default-features = false, features = [\"rt\", \"time\"] }\n";
    if template == "chat" {
        // The optional producer runs on every platform, independently
        // of the Unix-only PTY driver.
        cargo.push_str(ASYNC_RUNTIME);
        let tools = dependency_path(dir, &deps.join("rstui-devtools"))?;
        cargo.push_str(&format!("rstui-devtools = {{ path = \"{tools}\" }}\n"));
    }
    if matches!(
        template,
        "inbox" | "history" | "data_flow" | "traffic" | "settings" | "routes"
    ) {
        cargo.push_str("serde = { version = \"1\", features = [\"derive\"] }\n");
    }
    match template {
        "inbox" | "history" | "data_flow" => cargo.push_str("tempfile = \"3.27\"\n"),
        "tally" | "traffic" | "settings" | "queries" | "questionnaire" | "shortcuts" | "routes"
        | "reader" | "sync" => cargo.push_str("\n[dev-dependencies]\ntempfile = \"3.27\"\n"),
        _ => {}
    }
    match template {
        "inbox" => {
            cargo.push_str("\n[features]\nhttp = [\"rstui/http\"]\nsqlite = [\"rstui/sqlite\"]\n")
        }
        "questionnaire" => cargo.push_str("\n[features]\nsqlite = [\"rstui/sqlite\"]\n"),
        _ => {}
    }
    // The two terminal replays can export input timings on Unix.
    // Keep these dependencies in their own table after [features].
    if matches!(template, "reader" | "chat") {
        cargo.push_str("\n[features]\nasync = [\"rstui/async\", \"dep:tokio\"]\n");
        cargo.push_str("\n[target.'cfg(unix)'.dependencies]\n");
        if template == "reader" {
            cargo.push_str(ASYNC_RUNTIME);
        }
        cargo.push_str(
            "rustix = { version = \"1.1.6\", default-features = false, features = [\"time\"] }\n",
        );
        if template == "reader" {
            let tools = dependency_path(dir, &deps.join("rstui-devtools"))?;
            cargo.push_str(&format!("rstui-devtools = {{ path = \"{tools}\" }}\n"));
        }
    }
    Ok(cargo)
}

fn sources(root: &Path, template: &str) -> io::Result<Vec<(PathBuf, String)>> {
    let examples = root.join("crates/rstui/examples");
    if template == "chat" {
        // The live app and its driver share files with other workspace
        // benchmarks. Put them in normal modules in the generated package
        // and use the facade's re-exports for the low-level crates.
        let mut files = modules(&root.join("crates/rstui-kitchen-sink/examples/chat"))?;
        for (source, dest) in [
            (
                "rstui-kitchen-sink/examples/measurement/input.rs",
                "input.rs",
            ),
            (
                "rstui-kitchen-sink/examples/measurement/mod.rs",
                "measurement/mod.rs",
            ),
            ("rstui-bench/src/screen.rs", "measurement/screen.rs"),
        ] {
            files.push((
                PathBuf::from(dest),
                fs::read_to_string(root.join("crates").join(source))?,
            ));
        }
        for (_, text) in &mut files {
            *text = text
                .replace("\r\n", "\n")
                .replace("#[path = \"../measurement/input.rs\"]\n", "")
                .replace("#[path = \"../measurement/mod.rs\"]\n", "")
                .replace("#[path = \"../../../rstui-bench/src/screen.rs\"]\n", "")
                .replace("rstui_core::", "rstui::core::")
                .replace("rstui_data::", "rstui::data::")
                .replace("rstui_widgets::", "rstui::widgets::")
                .replace("rstui_runtime::", "rstui::runtime::")
                .replace("rstui_crossterm::", "rstui::terminal::");
        }
        return Ok(files);
    }
    let single = examples.join(format!("{template}.rs"));
    if single.is_file() {
        let text =
            fs::read_to_string(single)?.replace(&format!(" -p rstui --example {template}"), "");
        return Ok(vec![(PathBuf::from("main.rs"), text)]);
    }
    modules(&examples.join(template))
}

// Include new sibling modules even if their feature is off by default.
fn modules(directory: &Path) -> io::Result<Vec<(PathBuf, String)>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if entry.file_type()?.is_file() && entry.path().extension().is_some_and(|e| e == "rs") {
            files.push((
                PathBuf::from(entry.file_name()),
                fs::read_to_string(entry.path())?,
            ));
        }
    }
    if !files.iter().any(|(name, _)| name == Path::new("main.rs")) {
        return Err(invalid("missing example main.rs"));
    }
    Ok(files)
}

fn create(root: &Path, dir: &Path, template: &str) -> io::Result<()> {
    let &(_, summary, instructions) = TEMPLATES
        .iter()
        .find(|&&(key, _, _)| key == template)
        .ok_or_else(|| invalid(USAGE))?;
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
    let parent = dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let manifest = manifest(root, &parent.canonicalize()?.join(name), name, template)?;
    // Read all inputs before creating the destination. Missing files
    // and unknown templates must leave the filesystem untouched.
    let files = sources(root, template)?;
    let state = if matches!(
        template,
        "inbox" | "history" | "settings" | "tally" | "traffic" | "shortcuts"
    ) {
        format!(
            "\n\nState defaults to the `{name}` app directory. See `AppDir::State` in the source."
        )
    } else {
        String::new()
    };
    let readme = format!(
        "# {name}\n\n{summary}. Run `cargo run --release` in a terminal and `cargo test` for the tests.\n\n{instructions}{state}\n\nThe local rstui dependency points to the checkout used to create this app.\n"
    );
    fs::create_dir(dir)?;
    let src = dir.join("src");
    fs::create_dir(&src)?;
    for (file, content) in files {
        let dest = src.join(file);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(dest, content)?;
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
        for &(kind, summary, _) in TEMPLATES {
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
            let readme = fs::read_to_string(target.join("README.md")).unwrap();
            assert!(readme.contains(summary));
            if kind == "live" {
                assert!(manifest.contains("features = [\"async\"]"));
                assert!(manifest.contains("tokio = "));
            }
            if matches!(kind, "chat" | "reader") {
                assert!(manifest.contains("async = [\"rstui/async\", \"dep:tokio\"]"));
                assert!(manifest.contains("rstui-devtools = "));
                assert!(manifest.contains("[target.'cfg(unix)'.dependencies]"));
                assert!(manifest.contains("rustix = "));
            }
            if kind == "chat" {
                assert!(
                    manifest
                        .split("[features]")
                        .next()
                        .unwrap()
                        .contains("tokio = ")
                );
                assert!(readme.contains("--features async -- --inbox"));
                assert!(target.join("src/measurement/screen.rs").is_file());
                for file in [
                    "main.rs",
                    "input.rs",
                    "inbox.rs",
                    "view.rs",
                    "pointer.rs",
                    "soak.rs",
                    "measurement/mod.rs",
                ] {
                    let text = fs::read_to_string(target.join("src").join(file)).unwrap();
                    assert!(!text.contains("#[path ="));
                    assert!(!text.contains("rstui_runtime::"));
                    assert!(!text.contains("rstui_widgets::"));
                }
            }
            if matches!(kind, "inbox" | "questionnaire") {
                assert!(manifest.contains("sqlite = [\"rstui/sqlite\"]"));
            }
            if matches!(kind, "history" | "inbox" | "traffic" | "chat") {
                assert!(target.join("src/tests.rs").is_file());
            }
        }
        fs::remove_dir_all(temp).unwrap();
    }

    // The standalone manifest resolves a different set of features
    // and dependency paths from those used to test the example in-tree.
    #[test]
    #[ignore = "compiles every generated project, run separately in CI"]
    fn compile_generated_projects() {
        let root = crate::workspace_root();
        let temp = std::env::temp_dir().join(format!("rstui-starter-check-{}", std::process::id()));
        fs::create_dir(&temp).unwrap();
        let mut broken = Vec::new();
        for &(kind, _, _) in TEMPLATES {
            let dir = temp.join(kind);
            create(&root, &dir, kind).unwrap();
            let mut check = std::process::Command::new(env!("CARGO"));
            check
                .current_dir(&root)
                .args(["check", "--offline", "--all-targets", "--manifest-path"])
                .arg(dir.join("Cargo.toml"));
            if std::env::var_os("CARGO_TARGET_DIR").is_none() {
                check.arg("--target-dir").arg(root.join("target"));
            }
            if !check.status().unwrap().success()
                || (matches!(kind, "inbox" | "questionnaire" | "chat" | "reader")
                    && !check.arg("--all-features").status().unwrap().success())
            {
                broken.push(kind);
            }
        }
        fs::remove_dir_all(temp).unwrap();
        assert!(broken.is_empty(), "broken starters: {broken:?}");
    }

    #[test]
    fn all_facade_examples_have_a_starter() {
        for example in fs::read_dir(crate::workspace_root().join("crates/rstui/examples")).unwrap()
        {
            let example = example.unwrap().path();
            if example.extension().is_some_and(|e| e == "rs") || example.join("main.rs").is_file() {
                let name = example.file_stem().unwrap().to_str().unwrap();
                assert!(
                    TEMPLATES.iter().any(|&(kind, _, _)| kind == name),
                    "missing template for {name}"
                );
            }
        }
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
