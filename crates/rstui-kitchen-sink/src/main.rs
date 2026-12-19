//! The live entry point: the same [`KitchenSink`] App the headless
//! [`Harness`](rstui_runtime::Harness) tests drive, run full-screen on a real
//! terminal through [`rstui_crossterm::run_app`] — which owns the alternate
//! screen, raw mode, mouse + bracketed-paste + focus capture, the live event
//! loop, and panic-safe restore, all in one call.
//!
//! ```text
//! cargo run -p rstui-kitchen-sink
//! ```

use std::error::Error;

use rstui_core::Size;
use rstui_crossterm::run_app_with_observer;
use rstui_kitchen_sink::KitchenSink;

fn main() -> Result<(), Box<dyn Error>> {
    if std::env::args().any(|a| a == "--list-screens") {
        for label in KitchenSink::screen_labels() {
            println!("{label}");
        }
        return Ok(());
    }
    // `--list-themes`: print every selectable theme name and exit. The VHS
    // per-theme suite (`cargo xtask record themes`) shells out to this so
    // xtask stays dependency-free — the binary owns theme knowledge.
    if std::env::args().any(|a| a == "--list-themes") {
        for theme in rstui_theme::Theme::all() {
            println!("{}", theme.name);
        }
        return Ok(());
    }

    // `RSTUI_THEME="<name>"` skins the whole app with that gpui-component
    // theme (unknown names keep the built-in default). The seed size is
    // corrected by the first live `Event::Resize`; the terminal is already
    // restored by the time this returns, on success, error, or panic.
    // `RSTUI_THEME` (an explicit override) wins; otherwise reload whatever
    // the in-app theme picker last saved, so a picked theme survives a
    // restart.
    let mut app = KitchenSink::new(Size::new(120, 40));
    app = match std::env::var("RSTUI_THEME") {
        Ok(name) => app.with_theme(&name),
        Err(_) => app.load_saved_theme(),
    };
    // `RSTUI_KEYMAP="Vim"` picks a built-in map by name; a path to a
    // keymap config file (`id = keys` lines, see docs/keymaps.md) remaps
    // individual actions. Same typo-safe seam as RSTUI_THEME — no rebuild,
    // no in-app UI needed.
    if let Ok(km) = std::env::var("RSTUI_KEYMAP") {
        app = app.with_keymap(&km);
    }
    // Live DevTools (ADR 0018): the observer writes the app's caller-owned
    // perf meter every frame; `F12` toggles the overlay that reads the
    // same meter. The no-observer path is byte-identical, so wiring this
    // only adds the per-iteration timing taps — nothing else changes.
    let perf = app.perf_meter();
    let mut observer = rstui_devtools::DevToolsAdapter::new(&perf);
    rstui_widgets::RenderCache::new().scope(|| run_app_with_observer(app, &mut observer))?;
    Ok(())
}
