# Recording

Every GIF/MP4 in this documentation is produced by [VHS][vhs] from a `.tape`
script — so the media is **reproducible, reviewable in a diff, and never
hand-captured**. Regenerating it is one command. There is also a VHS-driven
end-to-end smoke that asserts the *real* crossterm binary still works.

[vhs]: https://github.com/charmbracelet/vhs

## Toolchain

```sh
brew install vhs ttyd ffmpeg
```

- `vhs` drives a headless terminal and renders the recording.
- `ttyd` is the terminal VHS attaches to.
- `ffmpeg` is only needed for the `.mp4` outputs (GIFs work without it).

In this environment the headless Chrome VHS uses cannot sandbox, so VHS must
run with `VHS_NO_SANDBOX=true`. Both entry points below set it for you.

## One command

```sh
# from the repo root, either of:
cargo xtask record [all|widgets|gallery|kitchen-sink|e2e|themes] [--check]
scripts/record-demos.sh [all|widgets|gallery|kitchen-sink|e2e] [--check]
```

| Target | What it produces |
|--------|------------------|
| `widgets` | one GIF per widget demo, including `rstui-keymap`, `rstui-code`, `rstui-ai` and `rstui-devtools` → `docs/widgets/media/<name>.gif` |
| `gallery` | the flagship hero GIF → `docs/widgets/media/gallery.gif` |
| `kitchen-sink` | the showcase at ~80×24 / ~120×40 / ~160×50 / ~200×60 → `docs/media/` |
| `e2e` | drives the kitchen sink, chat and terminal fixtures, captures terminal text |
| `e2e --check` | the above **plus** a regression assertion (see below) |
| `themes [name]` | one walkthrough per gpui-component theme (optional name filter) |
| `themes --check` | the above **plus** the per-theme marker assertion (see below) |
| `all` *(default)* | every target above |

`record` pre-builds all examples and the kitchen sink first, so recordings
have no compile noise and the tapes run fast. It is **not** a `cargo xtask ci`
gate — it needs the VHS toolchain, which is not a CI dependency (the same
posture as `bench`; ADR 0005).

Regenerate a subset by example stem, including the `_demo` suffix. Only the requested examples are built for this command.

```sh
cargo xtask record widgets --only=combobox_demo,virtual_table_demo,shortcut_recorder_demo,run_status_demo
cargo xtask record e2e --check
```

### Print a chart or a report

The chart examples use the same headless buffers as the tests. On a
terminal, `rstui::terminal::print_snapshot(terminal.backend().buffer())?`
writes the styled cells as ordinary lines. It leaves the cursor below the
report and keeps the terminal in cooked mode. A pipe or `NO_COLOR` selects
plain text. Set `FORCE_COLOR=3` to keep truecolor when capturing output.

```sh
cargo run --quiet -p rstui-widgets --example treemap_demo
cargo run --quiet -p rstui-widgets --example treemap_demo > report.txt
FORCE_COLOR=3 cargo run --quiet -p rstui-widgets --example treemap_demo > report.ansi
```

For repeated reports, reuse a `CrosstermBackend`, set its color level,
then call [`write_snapshot`](../crates/rstui-crossterm/src/backend/snapshot.rs)
and flush the writer as needed. The encoder reuses its storage. The
[400×120 allocation test](../scripts/components/report.rs) warms both
the encoder and its destination, then changes the first row on every write.
Each row includes trailing spaces. Hidden cells turn into spaces, and
control characters turn into replacement characters. Print outside a
running full-screen application so its next diff still describes the screen.

### Record the inbox and chat examples

Run these standalone tapes from the workspace root with the release
binaries. The inbox uses an isolated state directory under `target/vhs`
and reopens the saved selection, star and note. The chat tape pins two
rooms and sends a local reply.

```sh
cargo build --release -p rstui --example inbox
cargo build --release -p rstui-kitchen-sink --example chat
vhs vhs/inbox.tape
vhs vhs/chat.tape
```

The outputs are `docs/media/inbox.gif`, `target/vhs/inbox.txt` and
`target/vhs/chat.gif`. For automated checks of the same data workflows,
see [the app guide](building-apps.md#verify-the-app).

## How tapes are organised

```
vhs/
  common.tape                 # the single source of truth for shared Set directives
  gallery.tape                # the hero recording
  kitchen-sink/
    _tour.tape                # the shared scripted walkthrough (Sourced)
    kitchen-sink-80x24.tape   # Output + size, then Sources _tour.tape
    kitchen-sink-120x40.tape
    kitchen-sink-160x50.tape
    kitchen-sink-200x60.tape
  e2e/
    kitchen-sink-smoke.tape     # drives the real binary; Output is a .txt capture
    kitchen-sink-smoke.expect   # required substrings in the final frame
    kitchen-sink-dataviz.tape   # palette-drives the real binary through the
    kitchen-sink-dataviz.expect # observability/data-viz screens
  themes/
    walkthrough.expect          # theme-INVARIANT markers; per-theme tapes are generated
```

- Every tape `Source vhs/common.tape`, so theme/font/padding are defined once.
- Per-widget tapes are **generated** by `record` from the live example list
  (into `target/vhs/`, not committed) — so they can never go stale when a
  widget is added or renamed. Only the hand-tuned tapes are committed.
- VHS is always invoked with cwd = repo root, so `Source` and `Output` paths
  are repo-relative and identical for humans and the xtask task.

## The end-to-end regression gate

`record e2e --check` is the third testing layer (see [Testing](testing.md)).
It drives real crossterm binaries through fixed keystroke scripts and
checks the final terminal text against the markers in each `.expect` file.
The chat test pauses incoming messages, finds `team-9999` and sends a
local reply in the last channel.

This catches what the headless `Harness` cannot — crossterm event
translation, the panic-safe lifecycle, real terminal sizing — end to end. The
markers are header/footer/screen literals that are stable regardless of the
animation tick counter (kept in lock-step with the kitchen-sink test suite).

```sh
cargo xtask record e2e --check    # exit non-zero if a marker is missing
```

Add a new e2e scenario by dropping a `vhs/e2e/<name>.tape` whose `Output` is
`target/vhs/e2e/<name>.txt` plus a `vhs/e2e/<name>.expect` listing the
required substrings.

## The per-theme walkthrough suite

`record themes [--check]` is the e2e gate applied to **every
gpui-component theme**. For each theme `rstui-kitchen-sink --list-themes`
reports (so xtask stays dependency-free — the binary owns theme
knowledge), it generates a tape into `target/vhs/themes/<slug>.tape`
(not committed — it can never go stale) that:

1. launches the real binary under `RSTUI_THEME="<name>"`,
2. visits all 27 screens by exact label from `--list-screens` via the command palette (returning to the
   sidebar pane between each, so `:` is always the global chord and is
   never swallowed by a focused text screen),
3. opens the settings drawer, which renders the active theme name, then
   quits via the confirmation modal.

`--check` then asserts, per theme, every marker in the committed
`vhs/themes/walkthrough.expect` **plus the theme's own name**. The
invariant markers are `title()` fragments (the header renders the active
screen's title, so a present fragment proves the walkthrough actually
reached that screen — a sidebar *label* would match without navigating).
The theme-name marker proves the chosen theme booted and the drawer
rendered it (the launch echo is on a `target/debug/` line, which the
matcher excludes — a pass means the UI showed it).

```sh
cargo xtask record themes --check          # all themes (~15 min, opt-in)
cargo xtask record themes tokyo --check    # just the Tokyo Night variants
```

This is opt-in like the rest of `record` (it needs VHS); it is the
real-terminal companion to the deterministic `rstui-theme` fidelity
tests (`crates/rstui-theme/tests/themes.rs`).

## Keeping media current

When a widget or screen changes, the recording must be regenerated and the
docs re-checked. That whole responsibility is encoded in the
[`rstui-docs` skill](../.claude/skills/rstui-docs/SKILL.md) — it is the
maintenance contract for everything on this site.
