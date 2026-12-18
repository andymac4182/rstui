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
IMPL = re.compile(r"^impl[^\n]*?\bWidget for (&?\w+)[^\n]*\n(?:where\n[^{}]*\{\n)?    fn render\((?:mut )?self, area: Rect, buf: &mut Buffer\) \{", re.M)
DRAW = "        self.autoresize()?;"
FIELDS = ["fixture", "crate", "component", "samples", "allocations", "max_calls",
          "allocated_bytes", "total_ns", "min_ns", "own_allocations", "own_bytes",
          "max_ns", "over_1ms"]


def prepare(source, folder, repeats):
    crates = folder / "crates"
    for file in ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml"]:
        if (source / file).exists():
            shutil.copy2(source / file, folder)
    shutil.copytree(source / "crates", crates, ignore=shutil.ignore_patterns("target", ".git"))
    core = crates / "rstui-core" / "src"
    shutil.copy2(HERE / "probe.rs", core)
    with (core / "lib.rs").open("a") as f:
        f.write("\n#[doc(hidden)]\npub mod probe;\n")
    names = [("rstui-core", "Terminal::draw")]
    for path in sorted(crates.glob("*/src/**/*.rs")):
        package = path.relative_to(crates).parts[0]
        prefix = "crate" if package == "rstui-core" else "rstui_core"
        original = path.read_text()

        def mark(match):
            names.append((package, match[1]))
            return match[0] + f"\n        let _sample = {prefix}::probe::begin({len(names)-1});"

        text, count = IMPL.subn(mark, original)
        expected = len(re.findall(r"^impl[^\n]*?\bWidget for ", original, re.M))
        if expected != count:
            raise RuntimeError(f"Instrumented {count}/{expected} implementations in {path}")
        if path == core / "terminal.rs":
            assert text.count(DRAW) == 1
            text = text.replace(DRAW, "        let _draw = crate::probe::begin(0);\n" + DRAW)
        if original != text:
            path.write_text(text)
    assert len(names) == len(set(names)), "duplicate component ID"
    runner = crates / "rstui-kitchen-sink"
    with (runner / "Cargo.toml").open("a") as f:
        f.write('\n[dev-dependencies.rstui-ai]\npath = "../rstui-ai"\n')
    modules, runs = [], []
    for path in sorted(crates.glob("*/examples/*_demo.rs")):
        package = path.relative_to(crates).parts[0]
        if package not in ("rstui-widgets", "rstui-code", "rstui-ai", "rstui-jsonui", "rstui-theme", "rstui-devtools"):
            continue
        src = path.read_text()
        for constant in ("CANVAS", "WORKSPACE", "DIAGRAMS"):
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
    modules.append((HERE / "prepared.rs").read_text())
    runs.append('("supplement", supplement as fn()),')
    body = """
use rstui_devtools::alloc::{CountingAllocator, snapshot};
#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator::system();

fn main() {
    rstui_core::probe::COUNTERS.set(|| {
        let a = snapshot();
        (a.total_allocs, a.total_bytes)
    }).unwrap();
    let fixtures = [FIXTURES];
    for (name, run) in fixtures {
        rstui_core::probe::reset(SLOTS);
        run();
        rstui_core::probe::reset(SLOTS);
        for _ in 0..REPEATS { run(); }
        rstui_core::probe::report(name);
    }
    prepared();
}
"""
    body = body.replace("FIXTURES", "\n".join(runs)).replace("SLOTS", str(len(names))).replace("REPEATS", str(repeats))
    (runner / "examples").mkdir(exist_ok=True)
    (runner / "examples" / "component_probe.rs").write_text(
        "//! Generated headless component driver.\n" + "\n".join(modules) + body)
    return names


def check_budgets(path):
    """Keep every previously allocation-free widget at zero, including growth."""
    with (HERE / "budgets.csv").open() as f:
        budgets = {(r["crate"], r["component"]): int(r["max_calls"])
                   for r in csv.DictReader(f)}
    failures = []
    with path.open() as f:
        for row in csv.DictReader(f):
            item = row["crate"], row["component"]
            allowed = budgets.get(item, -1)
            if int(row["max_calls"]) > allowed or (allowed == 0 and int(row["allocated_bytes"])):
                failures.append(f"{row['fixture']} / {item}: {row['max_calls']} calls, "
                                f"{row['allocated_bytes']} bytes total, budget {allowed} calls/draw")
    if failures:
        sys.exit("Component allocation regressions or missing budgets\n" + "\n".join(failures))
    print("Component allocation budgets passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, default=ROOT)
    parser.add_argument("--repeats", type=int, default=20)
    parser.add_argument("--check", action="store_true",
                        help="check worst observed allocation calls against budgets.csv")
    parser.add_argument("--out", type=Path, default=ROOT / "target" / "components.csv")
    args = parser.parse_args()
    if args.repeats < 1:
        parser.error("--repeats must be positive")
    target = ROOT / "target" / "components"
    target.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=target) as tmp:
        names = prepare(args.source.resolve(), Path(tmp), args.repeats)
        print(f"Instrumenting {len(names)-1} widgets and Terminal::draw", file=sys.stderr)
        env = dict(os.environ, CARGO_TARGET_DIR=str(target / "build"))
        subprocess.run(["cargo", "build", "--release", "--offline", "-p", "rstui-kitchen-sink",
                        "--example", "component_probe"], cwd=tmp, env=env, check=True)
        binary = target / "build" / "release" / "examples" / "component_probe"
        result = subprocess.check_output([binary], cwd=tmp, text=True)
    seen = set()
    with args.out.open("w", newline="") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(FIELDS)
        for row in result.splitlines():
            if not row.startswith("RSTUI_SAMPLE,"):
                continue
            _, fixture, idx, *values = row.split(",")
            item = names[int(idx)]
            writer.writerow((fixture, *item, *values))
            seen.add(item)
    print(f"Covered {len(seen)-1}/{len(names)-1} widgets. Results in {args.out}")
    print("Verified allocation-free cached diagram replay and Markdown / Diff / Conversation scrolling")
    if set(names) != seen:
        print("Missing", sorted(set(names)-seen))
        sys.exit(1)
    if args.check:
        check_budgets(args.out)


if __name__ == "__main__":
    main()
