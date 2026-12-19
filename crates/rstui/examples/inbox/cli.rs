//! Example options and deterministic smoke run.
use super::{
    Inbox,
    model::{Config, Source},
};
use rstui::{core::Backend, prelude::*};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub(super) fn run() -> Result<()> {
    let mut state = None;
    let mut headless = false;
    let mut refresh = None;
    let mut sqlite = false;
    let mut source = Source::Demo;
    let mut feed_path: Option<PathBuf> = None;
    let mut cache: Option<PathBuf> = None;
    let mut source_set = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if matches!(arg.as_str(), "--source" | "--offline" | "--url")
            && std::mem::replace(&mut source_set, true)
        {
            return Err("choose one feed with --source, --url or --offline".into());
        }
        match arg.as_str() {
            "--state" => state = Some(PathBuf::from(args.next().ok_or("--state needs a path")?)),
            "--headless" => headless = true,
            "--refresh" => {
                let seconds: u32 = args
                    .next()
                    .ok_or("--refresh needs an interval in seconds")?
                    .parse()?;
                if seconds == 0 {
                    return Err("--refresh must be positive".into());
                }
                refresh = Some(std::time::Duration::from_secs(u64::from(seconds)));
            }
            "--source" | "--offline" => {
                let path = PathBuf::from(args.next().ok_or("feed option needs a path")?);
                source = if arg == "--source" {
                    Source::File(path.clone())
                } else {
                    Source::Offline(Document::json(JsonFile::new(&path, 1)).read_only())
                };
                feed_path = Some(path);
            }
            "--cache" => cache = Some(args.next().ok_or("--cache needs a path")?.into()),
            "--sqlite" => sqlite = true,
            #[cfg(feature = "http")]
            "--url" => {
                source = Source::Url(
                    args.next().ok_or("--url needs an endpoint")?,
                    Default::default(),
                )
            }
            #[cfg(not(feature = "http"))]
            "--url" => return Err("enable the http feature to use --url".into()),
            "--help" | "-h" => {
                println!(
                    "inbox [--headless] [--source feed.json | --url URL | --offline FILE] [--state PATH] [--sqlite] [--cache FILE] [--refresh SECONDS]\n\
                    --refresh periodically checks a live file or URL while browsing a focused terminal.\n\
                    --cache saves a feed for offline use. Use a distinct file per feed. --offline only reads this copy.\n\
                    Default feed has 10,000 channels. Headless mode edits only a private temporary store.\n\
                    Input is a JSON array or one object per line (.jsonl, .ndjson). Fields are id, room, subject and optional owner, replies and body.\n\
                    Press g to jump, / to filter, s to sort, space to star, n to edit a note, r to reload, i to inspect or q to quit."
                );
                return Ok(());
            }
            _ => return Err(format!("unknown option {arg}").into()),
        }
    }
    if refresh.is_some() && (headless || matches!(source, Source::Offline(_) | Source::Demo)) {
        return Err("--refresh requires an interactive --source or --url feed".into());
    }
    if cache.is_some() && matches!(source, Source::Offline(_)) {
        return Err("choose --cache for live updates or --offline for a saved feed".into());
    }
    let cache_for = |state: &Path| -> Result<Option<Document>> {
        separate_paths(state, feed_path.as_deref(), cache.as_deref())?;
        Ok(cache.as_ref().map(|path| {
            let doc = Document::json(JsonFile::new(path, 1));
            if headless { doc.read_only() } else { doc }
        }))
    };
    let name = if sqlite {
        "inbox.sqlite3"
    } else {
        "inbox.json"
    };
    if headless {
        let temp = tempfile::tempdir()?;
        let private = state.is_none();
        let path = state.unwrap_or_else(|| temp.path().join(name));
        if !private && !path.is_file() {
            return Err("specified headless state must exist".into());
        }
        let cfg = Config {
            cache: cache_for(&path)?,
            storage: storage(&path, sqlite, !private)?,
            source,
        };
        return RenderCache::new().scope(|| check(cfg, private, |draw| draw()));
    }
    let path = match state {
        Some(path) => path,
        None => AppDir::State.ensure(env!("CARGO_PKG_NAME"))?.join(name),
    };
    let cfg = Config {
        cache: cache_for(&path)?,
        storage: storage(&path, sqlite, false)?,
        source,
    };
    let size = rstui::terminal::CrosstermBackend::new(std::io::stdout()).size()?;
    let mut inbox = Inbox::new(cfg, size);
    inbox.observer = refresh.map(|period| QueryObserver::new(()).every(period));
    rstui::run(inbox)?;
    Ok(())
}
fn separate_paths(state: &Path, source: Option<&Path>, cache: Option<&Path>) -> Result<()> {
    fn path(p: &Path) -> std::io::Result<PathBuf> {
        match p.canonicalize() {
            Ok(v) => Ok(v),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => std::path::absolute(p),
            Err(e) => Err(e),
        }
    }
    let state = path(state)?;
    let source = source.map(path).transpose()?;
    let cache = cache.map(path).transpose()?;
    if source.as_ref() == Some(&state)
        || cache.as_ref() == Some(&state)
        || cache.is_some() && source == cache
    {
        return Err("use separate files for preferences, the feed and its cache".into());
    }
    Ok(())
}
fn storage(path: &Path, sqlite: bool, read_only: bool) -> Result<Document> {
    let doc = if sqlite {
        #[cfg(feature = "sqlite")]
        {
            Document::sqlite(path, "inbox", "preferences", 1)?
        }
        #[cfg(not(feature = "sqlite"))]
        return Err("enable the sqlite feature to use --sqlite".into());
    } else {
        Document::json(JsonFile::new(path, 1))
    };
    Ok(if read_only { doc.read_only() } else { doc })
}

fn key(h: &mut Harness<Inbox>, code: KeyCode) {
    h.handle(KeyEvent::from_code(code).into());
}
fn open(config: Config) -> Result<Harness<Inbox>> {
    let h = Harness::new(Inbox::new(config, Size::new(400, 120)), 400, 120);
    if !h.app().last_error.is_empty() {
        return Err(h.app().last_error.clone().into());
    }
    Ok(h)
}
pub(crate) fn check(
    config: Config,
    private: bool,
    measure: impl FnOnce(&mut dyn FnMut()),
) -> Result<()> {
    let mut h = open(config.clone())?;
    let count = h.app().layout.as_ref().map_or(0, TableModel::len);
    // Only the built-in feed is guaranteed to be identical after a restart.
    if private && matches!(config.source, Source::Demo) && count != 0 {
        key(&mut h, KeyCode::End);
        let id = h.app().selected().expect("last visible item");
        key(&mut h, KeyCode::Char(' '));
        key(&mut h, KeyCode::Char('n'));
        h.handle(Event::Paste("review tomorrow".into()));
        key(&mut h, KeyCode::Enter);
        if !h.app().last_error.is_empty() {
            return Err(h.app().last_error.clone().into());
        }
        key(&mut h, KeyCode::Char('q'));
        assert!(!h.is_running());
        drop(h);
        h = open(config)?;
        let board = h.app().resource().value.expect("reopened");
        assert_eq!(h.app().selected(), Some(id));
        assert!(board.is_starred(id));
        assert_eq!(board.note(id), "review tomorrow");
        println!("PASS saved and reopened a star, note and selected channel");
    }
    if count == 0 {
        assert!(h.snapshot().contains("No matches"));
        println!("PASS empty result");
        return Ok(());
    }
    key(&mut h, KeyCode::Home);
    let stride = (count.saturating_sub(1)).clamp(1, 500);
    let step = |h: &mut Harness<Inbox>, i: usize| {
        key(
            h,
            if i / stride % 2 == 0 {
                KeyCode::Down
            } else {
                KeyCode::Up
            },
        )
    };
    for i in 0..100 {
        step(&mut h, i)
    }
    let clock = Instant::now();
    measure(&mut || {
        for i in 100..1100 {
            step(&mut h, i)
        }
    });
    println!(
        "400×120, {count} rows, 1000 frames, {:.1} fps",
        1000. / clock.elapsed().as_secs_f64()
    );
    Ok(())
}
