#!/usr/bin/env python3
"""Profile each Widget implementation using the repository's headless examples."""

import argparse
import csv
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile


HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
TARGET = Path(os.getenv("CARGO_TARGET_DIR", ROOT / "target")).resolve()
IMPL = re.compile(r"^impl[^\n]*?\bWidget for (&?\w+)[^\n]*\n(?:where\n[^{}]*\{\n)?    fn render\((?:mut )?self, area: Rect, buf: &mut Buffer\) \{", re.M)
DRAW = "        self.autoresize()?;"
ALLOCATION_REPEATS = 20
FIELDS = ["fixture", "crate", "component", "samples", "allocations", "max_calls",
          "allocated_bytes", "total_ns", "min_ns", "own_allocations", "own_bytes",
          "max_ns", "over_1ms", "samples_400x120", "total_ns_400x120",
          "p99_ns_400x120", "max_ns_400x120", "over_1ms_400x120", "deallocations", "reallocations"]


def instrument_reallocations(path):
    """Older --source worktrees need the same counter in the temporary copy."""
    src = path.read_text()
    if "pub fn reallocations()" in src:
        return
    hook = "if !new_ptr.is_null() {"
    if src.count(hook) != 1 or "System.realloc(ptr, layout, new_size)" not in src:
        sys.exit("Unsupported --source counting allocator, cannot measure reallocations")
    src = src.replace(hook, hook + "\n            TOTAL_REALLOCS.fetch_add(1, REL);")
    path.write_text(src + """
static TOTAL_REALLOCS: AtomicU64 = AtomicU64::new(0);
pub fn reallocations() -> u64 { TOTAL_REALLOCS.load(REL) }
""")


def prepare(source, folder, repeats, *, pointers=False):
    crates = folder / "crates"
    for file in ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml"]:
        if (source / file).exists():
            shutil.copy2(source / file, folder)
    shutil.copytree(source / "crates", crates, ignore=shutil.ignore_patterns("target", ".git"))
    instrument_reallocations(crates / "rstui-devtools/src/alloc.rs")
    core = crates / "rstui-core" / "src"
    shutil.copy2(HERE / "probe.rs", core)
    with (core / "lib.rs").open("a") as f:
        f.write("\n#[doc(hidden)]\npub mod probe;\n")
    if pointers:
        if __package__:
            from . import targets
        else:
            import targets
    names = [] if pointers else [("rstui-core", "Terminal::draw")]
    for path in sorted(crates.glob("*/src/**/*.rs")):
        package = path.relative_to(crates).parts[0]
        prefix = "crate" if package == "rstui-core" else "rstui_core"
        original = path.read_text()

        def mark(match):
            if pointers:
                return match[0] + targets.inject(package, match[1], names)
            names.append((package, match[1]))
            return match[0] + f"\n        let _sample = {prefix}::probe::begin({len(names)-1}, buf.area());"

        text, count = IMPL.subn(mark, original)
        expected = len(re.findall(r"^impl[^\n]*?\bWidget for ", original, re.M))
        if expected != count:
            raise RuntimeError(f"Instrumented {count}/{expected} implementations in {path}")
        if not pointers and path == core / "terminal.rs":
            assert text.count(DRAW) == 1
            text = text.replace(DRAW, "        let _draw = crate::probe::begin(0, self.last_known_area);\n" + DRAW)
        if path == core / "backend.rs":
            # Override the in-memory terminal surface only in this temporary
            # build. Keep each demo's own child layout, data and interactions.
            ctor = "    pub fn new(width: u16, height: u16) -> Self {"
            assert text.count(ctor) == 1
            text = text.replace(ctor, ctor + "\n        let (width, height) = crate::probe::grid(width, height);")
        if original != text:
            path.write_text(text)
    if pointers:
        prepared_queries = targets.models((HERE / "pointer_models.rs").read_text(), names)
        missing = targets.inventory() - {name for _, name in names}
        if missing:
            raise RuntimeError(f"Missing pointer probes: {sorted(missing)}")
    assert len(names) == len(set(names)), "duplicate component ID"
    runner = crates / "rstui-kitchen-sink"
    with (runner / "Cargo.toml").open("a") as f:
        f.write('\n[dev-dependencies.rstui-ai]\npath = "../rstui-ai"\n')
        if (crates / "rstui-ai/src/ag_ui").is_dir():
            f.write('features = ["ag-ui"]\n')
        if (crates / "rstui/src/json_form").is_dir():
            f.write('\n[dev-dependencies.rstui]\npath = "../rstui"\ndefault-features = false\nfeatures = ["data"]\n')
    modules, runs = [], []
    for path in sorted(crates.glob("*/examples/*_demo.rs")):
        package = path.relative_to(crates).parts[0]
        if package not in ("rstui-widgets", "rstui-keymap", "rstui-code", "rstui-ai", "rstui-jsonui", "rstui-theme", "rstui-devtools"):
            continue
        src = path.read_text()
        for constant in ("CANVAS", "WORKSPACE", "DIAGRAMS", "DOC"):
            src = src.replace(f"\nconst {constant}:", f"\npub(super) const {constant}:")
        if path.stem == "theme_picker_demo":
            # The save/load demo touches a file. Only exercise its view.
            src = src.replace("use rstui_theme::{Theme, ", "use rstui_theme::{")
            src = src.split("    // Persistence round-trips")[0] + "\n}\n"
        assert src.count("\nfn main() {") == 1, path
        src = src.replace("\nfn main() {", "\npub fn main() {")
        modules.append(f"mod {path.stem} {{\n{src}\n}}")
        runs.append(f'("{path.stem}", {path.stem}::main as fn()),')
    modules.append((HERE / "fixtures.rs").read_text())
    if (crates / "rstui-widgets/src/virtual_view.rs").exists():
        extra = (HERE / "extra.rs").read_text()
        states = [HERE / (path.stem.removesuffix("_demo") + "_states.rs")
                  for path in sorted(crates.glob("*/examples/*_demo.rs"))]
        if (crates / "rstui-widgets/tests/calendar_layout.rs").exists():
            states.append(HERE / "calendar_states.rs")
        if (crates / "rstui/src/json_form").is_dir():
            states.append(HERE / "json_form_states.rs")
        if (crates / "rstui-devtools/src/session/ranks.rs").exists():
            states.append(HERE / "history_states.rs")
        if (crates / "rstui-devtools/src/panels").exists():
            states.append(HERE / "widget_panels.rs")
        extra = extra.replace("// EXTRA_WIDGET_STATES",
                              "\n".join(p.read_text() for p in states if p.exists()))
        modules.append(extra)
        runs.append('("additional-states", additional_states as fn()),')
    if (crates / "rstui-widgets/src/bar_fill/tests.rs").exists():
        modules.append((HERE / "distributions.rs").read_text())
        runs.extend([
            '("dense-glyphs", dense_heatmap::<true> as fn()),',
            '("dense-rgb", dense_heatmap::<false> as fn()),',
            '("dense-histogram", dense_histogram as fn()),',
        ])
    if pointers:
        modules.append(prepared_queries)
        runs.append('("prepared-targets", model_targets as fn()),')
    modules.append((HERE / "prepared.rs").read_text())
    runs.append('("supplement", supplement as fn()),')
    body = """
use rstui_devtools::alloc::{CountingAllocator, snapshot};
#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator::system();

fn main() {
    rstui_core::probe::COUNTERS.set(|| {
        let a = snapshot();
        (a.total_allocs, a.total_bytes, a.total_deallocs, rstui_devtools::alloc::reallocations())
    }).unwrap();
    let wide = std::env::args().any(|arg| arg == "--full-screen");
    rstui_core::probe::FULL_SCREEN.store(wide, std::sync::atomic::Ordering::Relaxed);
    let repeats = if std::env::args().any(|arg| arg == "--allocation-profile") {
        PROFILE_COUNT
    } else {
        REPEATS
    };
    let fixtures = [FIXTURES];
    let rounds: usize = std::env::args()
        .find_map(|s| s.strip_prefix("--rounds=").map(|r| r.parse().unwrap()))
        .unwrap_or(1);
    assert!((1..=repeats).contains(&rounds));
    let mut totals: Vec<_> = (0..if rounds > 1 { fixtures.len() } else { 0 })
        .map(|_| rstui_core::probe::Aggregate::default()).collect();
    let mut measured = 0;
    for round in 0..rounds {
        let batch = repeats / rounds + usize::from(round < repeats % rounds);
        measured += batch;
        for i in 0..fixtures.len() {
            // Alternate direction so the same fixture is not always last.
            let index = if round % 2 == 0 { i } else { fixtures.len() - 1 - i };
            let (name, run) = fixtures[index];
            let measure = || {
                rstui_core::probe::reset(SLOTS);
                run();
                rstui_core::probe::measure(batch);
                for _ in 0..batch { run(); }
            };
            PROFILE
            if rounds == 1 {
                rstui_core::probe::report(name);
            } else {
                totals[index].capture();
            }
        }
    }
    assert_eq!(measured, repeats);
    if rounds > 1 {
        for ((name, _), mut results) in fixtures.into_iter().zip(totals) {
            results.report(name);
        }
    }
    rstui_core::probe::FULL_SCREEN.store(false, std::sync::atomic::Ordering::Relaxed);
    prepared();
}
"""
    profile = "measure();"
    if (crates / "rstui-widgets/src/render_cache.rs").exists():
        modules.append((HERE / "steady.rs").read_text())
        for required, probe in [("src/message_feed.rs", "timeline"),
                                ("examples/sheet_demo.rs", "sheet"),
                                ("src/virtual_table/model/ranges.rs", "ranges"),
                                ("examples/filter_bar_demo.rs", "filters"),
                                ("examples/tree_table_demo.rs", "tree_rows"),
                                ("src/request_id.rs" if (crates / "rstui-widgets/src/request_id.rs").exists()
                                 else "../rstui-core/src/request_id.rs", "form_inputs"),
                                ("examples/generated_form_demo.rs", "schema"),
                                ("examples/document_outline_demo.rs", "outline"),
                                ("examples/example_tabs_demo.rs", "examples"),
                                ("../rstui-code/examples/code_block_demo.rs", "code_block"),
                                ("../rstui-keymap/examples/shortcut_preferences_demo.rs", "shortcut_preferences"),
                                ("tests/calendar_layout.rs", "calendar"),
                                ("examples/field_demo.rs", "field"),
                                ("examples/mesh_demo.rs", "mesh"),
                                ("examples/network_demo.rs", "force"),
                                ("../rstui-ai/tests/targets.rs", "ai_actions"),
                                ("../rstui-ai/src/run_status.rs", "run_actions"),
                                ("../rstui-ai/src/agent_tree.rs", "agent_controls"),
                                ("tests/canvas_labels.rs", "canvas_labels"),
                                ("../rstui-jsonui/tests/layout.rs", "surface"),
                                ("../rstui-jsonui/tests/state_paths.rs", "state_paths"),
                                ("../rstui-jsonui/tests/wire.rs", "wire"),
                                ("../rstui-data/tests/delta.rs", "delta"),
                                ("../rstui-jsonui/tests/standard.rs", "standard"),
                                ("../rstui-ai/tests/ag_ui.rs", "ag_ui"),
                                ("../rstui/src/json_form", "json_form"),
                                ("../rstui-devtools/src/inspector", "inspector_actions"),
                                ("../rstui-keymap/src/dispatch_index.rs", "key_dispatch"),
                                ("../rstui-keymap/src/alternatives.rs", "configure_keys"),
                                ("../rstui-runtime/src/differential.rs", "replay"),
                                ("src/bar_fill.rs", "bar_draws"),
                                ("src/canvas/pixels.rs", "canvas_pixels"),
                                ("src/bar_fill/tests.rs", "bar_hits"),
                                ("src/chart_math.rs", "flow_charts"),
                                ("../rstui-crossterm/src/backend/snapshot.rs", "report"),
                                ("../rstui-crossterm/src/clipboard.rs", "clipboard"),
                                ("src/form_state/schema/conditions.rs", "conditional"),
                                ("../rstui/src/json_form/decode/objects.rs", "json_nested"),
                                ("src/diagram_view.rs", "diagram_layers"),
                                ("../rstui-ai/src/tool/document.rs", "prepared_cards"),
                                ("../rstui-code/src/diff/document.rs", "diff_scrolling"),
                                ("src/form_state/schema/array.rs", "array_steady")]:
            if (crates / "rstui-widgets" / required).exists():
                modules.append((HERE / f"{probe}.rs").read_text())
                body = body.replace("    prepared();", f"    {probe}_updates();\n    prepared();")
        body = body.replace("    prepared();", "    prepared();\n    steady();")
        profile = """
        if std::env::args().any(|s| s == "--cold") {
            measure();
        } else {
            rstui_widgets::RenderCache::new().scope(measure);
        }
        """
    if (crates / "rstui-ai/src/transcript.rs").exists():
        modules.append((HERE / "indexed.rs").read_text())
        body = body.replace("    prepared();", "    prepared();\n    indexed();")
    body = body.replace("PROFILE_COUNT", str(ALLOCATION_REPEATS))
    body = body.replace("PROFILE", profile)
    body = body.replace("FIXTURES", "\n".join(runs)).replace("SLOTS", str(len(names))).replace("REPEATS", str(repeats))
    (runner / "examples").mkdir(exist_ok=True)
    (runner / "examples" / "component_probe.rs").write_text(
        "//! Generated headless component driver.\n" + "\n".join(modules) + body)
    return names


def check_budgets(path, pointer_names=None):
    """Require the same exact inventory and zero heap calls in either cache mode."""
    if pointer_names is not None:
        budgets = dict.fromkeys(pointer_names, 0)
    else:
        budgets = {}
        with (HERE / "budgets.csv").open() as f:
            for row in csv.DictReader(f):
                item = row["crate"], row["component"]
                calls = int(row["max_calls"])
                if item in budgets or calls != 0:
                    sys.exit(f"Duplicate or invalid allocation budget for {item}: {calls}")
                budgets[item] = calls
    failures = []
    seen = set()
    with path.open() as f:
        for row in csv.DictReader(f):
            item = row["crate"], row["component"]
            seen.add(item)
            peak = int(row["max_calls"])
            total = int(row["allocations"])
            count = int(row["samples"])
            size = int(row["allocated_bytes"])
            frees = int(row["deallocations"])
            resizes = int(row["reallocations"])
            if item not in budgets or count < 1 or peak or total or size or frees or resizes:
                failures.append(f"{row['fixture']} / {item}: {peak} peak calls, "
                                f"{total} calls, {size} bytes, {resizes} reallocations and {frees} frees across {count} samples")
    for missing in sorted(budgets.keys() - seen):
        failures.append(f"Missing component {missing}")
    if failures:
        sys.exit("Component allocation regressions or missing budgets\n" + "\n".join(failures))
    print("Component allocation budgets passed")


def check_frame_times(path):
    """Check each full-screen fixture independently, including complete draws."""
    results = []
    failures = []
    with path.open() as f:
        for row in csv.DictReader(f):
            n = int(row["samples_400x120"])
            if not n:
                continue
            mean = int(row["total_ns_400x120"]) / n
            p99 = int(row["p99_ns_400x120"])
            label = f"{row['fixture']} / {row['component']}"
            results.append((mean, p99, label))
            if n < 100 or mean >= 1_000_000 or p99 > 1_000_000:
                failures.append(f"{label}: {n} samples, mean {mean/1000:.1f} µs, "
                                f"p99 {p99/1000:.1f} µs")
    if not results:
        sys.exit("No 400x120 frame times recorded")
    if failures:
        sys.exit("400x120 frame budget missed\n" + "\n".join(failures))
    worst = max(results)
    tail = max(results, key=lambda row: row[1])
    print(f"All {len(results)} 400x120 fixture/component pairs passed. "
          f"Slowest mean {worst[0]/1000:.1f} µs ({worst[2]}), "
          f"highest p99 {tail[1]/1000:.1f} µs ({tail[2]})")


def write_summary(source, output):
    """Keep the slowest mean and p99 for each implementation independently."""
    if output.resolve() == source.resolve():
        sys.exit("Use separate paths for --summary and --out")
    groups = {}
    with source.open() as f:
        for row in csv.DictReader(f):
            n = int(row["samples_400x120"])
            if n:
                groups.setdefault((row["crate"], row["component"]), []).append(row)
    with output.open("w", newline="") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(["crate", "component", "fixtures", "samples_400x120",
                         "max_calls", "allocated_bytes", "slowest_mean_us",
                         "min_calls_per_second", "mean_fixture", "highest_p99_us", "p99_fixture",
                         "over_1ms_400x120", "max_us", "max_fixture", "deallocations", "reallocations"])
        for (crate, component), rows in sorted(groups.items()):
            def mean(row):
                return int(row["total_ns_400x120"]) / int(row["samples_400x120"])

            slow = max(rows, key=mean)
            tail = max(rows, key=lambda r: int(r["p99_ns_400x120"]))
            peak = max(rows, key=lambda r: int(r["max_ns_400x120"]))
            per_second = int(1e9 / mean(slow)) if mean(slow) else ""
            writer.writerow([crate, component, len(rows),
                             sum(int(r["samples_400x120"]) for r in rows),
                             max(int(r["max_calls"]) for r in rows),
                             sum(int(r["allocated_bytes"]) for r in rows),
                             f"{mean(slow) / 1000:.3f}", per_second, slow["fixture"],
                             f"{int(tail['p99_ns_400x120']) / 1000:.3f}", tail["fixture"],
                             sum(int(r["over_1ms_400x120"]) for r in rows),
                             f"{int(peak['max_ns_400x120']) / 1000:.3f}", peak["fixture"],
                             sum(int(r["deallocations"]) for r in rows),
                             sum(int(r["reallocations"]) for r in rows)])
    print(f"Full-screen component summary in {output}")


def profile_order(*, cold=False, wide=False, check=False, timed=False):
    """Return (no shared cache, full size, enforce timing) per process."""
    if not check or (cold and not timed):
        return [(cold, wide or timed, timed)]
    modes = (True,) if cold else (False, True)
    sizes = (True,) if wide else (False, True)
    runs = [(mode, size, False) for size in sizes for mode in modes]
    if timed:
        runs.extend((mode, True, True) for mode in modes)
    return runs


def result_path(path, companion):
    """Keep the original path for single-mode requests and the warm pass."""
    if path is None or not companion:
        return path
    return path.with_name(f"{path.stem}-cold{path.suffix}")


def result_paths(args, cold):
    """Plan all CSV names before building so no pass overwrites another."""
    combined = args.check and args.check_frames
    profiles = profile_order(cold=cold, wide=args.full_screen, check=args.check,
                             timed=args.check_frames)
    base = "targets" if args.pointers else "components"
    outputs = set()
    for position, (uncached, wide, timed) in enumerate(profiles):
        suffix = ("-400x120" if wide else "") + ("-cold" if uncached else "")
        if combined and timed:
            suffix += "-frames"
        companion = uncached and not cold
        use_out = timed if combined else wide == args.full_screen or not position
        path = (result_path(args.out, companion) if args.out and use_out
                else TARGET / f"{base}{suffix}.csv")
        summary = result_path(args.summary, companion) if timed else None
        for dest in (path, summary):
            if dest is not None:
                if dest.resolve() in outputs:
                    sys.exit(f"Use separate paths for --summary, --out and other profiles: {dest}")
                outputs.add(dest.resolve())
        yield uncached, wide, timed, path, summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, default=ROOT)
    parser.add_argument("--repeats", type=int, help="default 20, or 100 with --check-frames")
    parser.add_argument("--rounds", type=int, default=1,
                        help="interleave the timing pass over this many batches, pooling every sample")
    parser.add_argument("--check-frames", action="store_true",
                        help="require zero allocations, mean <1 ms and p99 ≤1 ms on 400x120")
    parser.add_argument("--check", action="store_true",
                        help="check zero allocations, reallocations and frees in both cache modes unless --cold")
    parser.add_argument("--cold", action="store_true", help="only run without the shared RenderCache")
    parser.add_argument("--pointers", action="store_true",
                        help="measure pointer queries on fixture widgets instead of rendering costs")
    parser.add_argument("--full-screen", action="store_true",
                        help="use a 400x120 test terminal and check actual surface coverage")
    parser.add_argument("--out", type=Path, help="CSV path. Combined checks give uncached results a -cold suffix")
    parser.add_argument("--summary", type=Path,
                        help="write one row per component after a passing --check-frames run")
    args = parser.parse_args()
    if args.summary and not args.check_frames:
        parser.error("--summary requires --check-frames")
    combined = args.check and args.check_frames
    cached = (args.source / "crates/rstui-widgets/src/render_cache.rs").exists()
    if args.repeats is None:
        args.repeats = 100 if args.check_frames else ALLOCATION_REPEATS
    if args.check_frames and args.repeats < 100:
        parser.error("--check-frames requires at least 100 repeats")
    if args.repeats < 1:
        parser.error("--repeats must be positive")
    if not 1 <= args.rounds <= args.repeats or (args.rounds != 1 and not args.check_frames):
        parser.error("--rounds needs --check-frames and a value from 1 to --repeats")
    profiles = list(result_paths(args, args.cold or not cached))
    target = TARGET / "components"
    target.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=target) as tmp:
        names = prepare(args.source.resolve(), Path(tmp), args.repeats, pointers=args.pointers)
        mode = (f"{len(names)} pointer queries" if args.pointers
                else f"{len(names)-1} widgets and Terminal::draw")
        print(f"Instrumenting {mode}", file=sys.stderr)
        env = dict(os.environ, CARGO_TARGET_DIR=str(target / "build"))
        subprocess.run(["cargo", "build", "--release", "--offline", "-p", "rstui-kitchen-sink",
                        "--example", "component_probe"], cwd=tmp, env=env, check=True)
        binary = target / "build" / "release" / "examples" / "component_probe"
        # A combined check uses the same release executable for all
        # passes. Run the timing gate last so earlier profiles also report
        # allocation results on a busy host. Each pass gets a fresh process.
        references = {}
        for uncached, wide, timed, path, summary in profiles:
            flags = ["--cold"] if uncached else []
            if timed:
                flags.append(f"--rounds={args.rounds}")
            if combined and not timed:
                flags.append("--allocation-profile")
            if wide:
                flags.append("--full-screen")
            # Large terminal snapshots can total hundreds of megabytes. Keep
            # the profiler stream on stderr and discard demonstration output.
            run = subprocess.run([binary, *flags], cwd=tmp, text=True,
                                 stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
            if run.returncode:
                print(run.stderr[-1800:], file=sys.stderr)
                run.check_returncode()
            counts = save_samples(run.stderr, names, path, args.check or timed, uncached, wide, pointers=args.pointers)
            if combined and wide and not timed:
                references[uncached] = counts
            if timed:
                if combined:
                    check_repeats(references.get(uncached), counts, args.repeats)
                check_frame_times(path)
                if summary:
                    write_summary(path, summary)
    print("Verified cached diagram replay and Markdown / Diff / Conversation scrolling")


def save_samples(result, names, path, check, cold, wide, *, pointers=False):
    print("Cold (no shared cache)" if cold else "Warmed RenderCache",
          "400x120" if wide else "demo dimensions")
    seen = set()
    full = set()
    counts = {}
    with path.open("w", newline="") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(FIELDS)
        for row in result.splitlines():
            if not row.startswith("RSTUI_SAMPLE,"):
                continue
            _, fixture, idx, *values = row.split(",")
            item = names[int(idx)]
            sample = (fixture, *item, *values)
            if len(sample) != len(FIELDS):
                sys.exit(f"Unexpected probe fields for {fixture} / {item}")
            writer.writerow(sample)
            seen.add(item)
            n = int(sample[FIELDS.index("samples")])
            large = int(sample[FIELDS.index("samples_400x120")])
            key = (fixture, *item)
            if key in counts or not 0 <= large <= n or not n:
                sys.exit(f"Duplicate or invalid sample counts for {key}")
            counts[key] = (n, large)
            if large:
                full.add(item)
    other = 0 if pointers else 1
    kind = "pointer queries" if pointers else "widgets"
    print(f"Covered {len(seen)-other}/{len(names)-other} {kind}. Results in {path}")
    if set(names) != seen:
        print("Missing", sorted(set(names)-seen))
        sys.exit(1)
    if wide:
        print(f"Covered {len(full)-other}/{len(names)-other} {kind} on 400x120 buffers")
        if set(names) != full:
            print("Missing on full screen", sorted(set(names) - full))
            sys.exit(1)
    if check:
        check_budgets(path, names if pointers else None)
    return counts


def check_repeats(reference, timed, repeats):
    """Every timed fixture must do the same work as in the allocation pass."""
    if reference is None or not timed:
        sys.exit("Missing full-screen component samples")
    different = reference.keys() ^ timed.keys()
    if different:
        sys.exit(f"Full-screen fixtures changed between passes: {sorted(different)}")
    for key, counts in timed.items():
        for actual, base in zip(counts, reference[key]):
            if actual * ALLOCATION_REPEATS != base * repeats:
                sys.exit(f"Wrong sample count for {key}: {counts} at {repeats} repeats "
                         f"vs {reference[key]} at {ALLOCATION_REPEATS}")


if __name__ == "__main__":
    main()
