"""Exercise full-screen allocation, timing and coverage checks."""

from contextlib import redirect_stderr, redirect_stdout
import csv
from io import StringIO
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import run
import targets


class ProfileTests(unittest.TestCase):
    def test_source_counter_instruments_only_the_known_success_branch(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "alloc.rs"
            path.write_text("fn realloc() {}")
            with self.assertRaisesRegex(SystemExit, "Unsupported --source"):
                run.instrument_reallocations(path)
            path.write_text("let new_ptr = System.realloc(ptr, layout, new_size);\n"
                            "if !new_ptr.is_null() { }")
            run.instrument_reallocations(path)
            run.instrument_reallocations(path)
            self.assertEqual(path.read_text().count("TOTAL_REALLOCS.fetch_add"), 1)

    def test_combined_check_adds_a_separate_timing_pass(self):
        sizes = [(c, w, False) for w in [False, True] for c in [False, True]]
        timing = [(False, True, True)]
        self.assertEqual(run.profile_order(check=True), sizes)
        self.assertEqual(run.profile_order(timed=True), timing)
        self.assertEqual(run.profile_order(check=True, timed=True),
                         sizes + timing + [(True, True, True)])
        self.assertEqual(run.profile_order(cold=True, timed=True), [(True, True, True)])
        self.assertEqual(run.profile_order(cold=True, timed=True, check=True),
                         [(True, False, False), (True, True, False), (True, True, True)])
        self.assertEqual(run.profile_order(wide=True, check=True),
                         [(False, True, False), (True, True, False)])

    def test_uncached_output_preserves_path_for_single_profile(self):
        path = Path("fixture.report.csv")
        self.assertEqual(run.result_path(path, False), path)
        self.assertEqual(run.result_path(path, True), Path("fixture.report-cold.csv"))
        self.assertIsNone(run.result_path(None, True))

    def test_csv_names_cannot_collide_with_companion_outputs(self):
        for out, summary in [("a.csv", "a.csv"), ("a.csv", "a-cold.csv"),
                             ("a-cold.csv", "a.csv"), (str(run.TARGET / "components.csv"), "a.csv")]:
            flags = ["run.py", "--check", "--check-frames", "--out", out, "--summary", summary]
            with self.subTest(out=out, summary=summary), patch("sys.argv", flags):
                with self.assertRaisesRegex(SystemExit, "Use separate paths"):
                    run.main()

    def test_timed_pass_cannot_skip_or_repeat_work(self):
        key = ("scroll", "widgets", "Card")
        base = {key: (40, 20)}
        run.check_repeats(base, {key: (206, 103)}, 103)
        for counts in [(205, 103), (207, 103), (206, 102), (206, 104)]:
            with self.subTest(counts=counts), self.assertRaisesRegex(SystemExit, "Wrong sample"):
                run.check_repeats(base, {key: counts}, 103)
        with self.assertRaisesRegex(SystemExit, "fixtures changed"):
            run.check_repeats(base, {("other", "widgets", "Card"): (206, 103)}, 103)
        for ref, timed in [(None, base), (base, {})]:
            with self.assertRaisesRegex(SystemExit, "Missing full-screen"):
                run.check_repeats(ref, timed, 20)

    def test_summary_requires_a_timing_pass(self):
        with patch("sys.argv", ["run.py", "--summary", "unused"]), redirect_stderr(StringIO()) as err:
            with self.assertRaises(SystemExit):
                run.main()
        self.assertIn("--summary requires", err.getvalue())

    def test_one_size_and_uncached_sources_remain_independent(self):
        for cold, wide in [(True, False), (True, True)]:
            self.assertEqual(run.profile_order(cold=cold, wide=wide, check=True),
                             [(cold, wide, False)])
        self.assertEqual(run.profile_order(),
                         [(False, False, False)])

    def test_reject_invalid_timing_rounds_before_copying_sources(self):
        for flags in [["--rounds", "2"], ["--check-frames", "--rounds", "0"],
                      ["--check-frames", "--rounds", "101"]]:
            with self.subTest(flags=flags), redirect_stderr(StringIO()) as stderr:
                with patch("sys.argv", ["run.py", *flags]), self.assertRaises(SystemExit):
                    run.main()
                self.assertIn("--rounds needs", stderr.getvalue())


class AllocationTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        root = Path(folder.name)
        patcher = patch.object(run, "HERE", root)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.path = root / "samples.csv"
        self.header = "crate,component,max_calls\n"
        self.budget = root / "budgets.csv"
        self.budget.write_text(self.header + "widgets,Card,0\n")

    def check(self, **values):
        defaults = dict(fixture="scroll", crate="widgets", component="Card",
                        samples=20, allocations=0, max_calls=0, allocated_bytes=0, deallocations=0, reallocations=0)
        with self.path.open("w", newline="") as stream:
            writer = csv.DictWriter(stream, run.FIELDS)
            writer.writeheader()
            writer.writerow({**defaults, **values})
        with redirect_stdout(StringIO()):
            run.check_budgets(self.path)

    def test_require_all_zero_even_if_one_counter_is_zero(self):
        self.check()
        for counter in ("max_calls", "allocated_bytes", "allocations", "deallocations", "reallocations"):
            with self.subTest(counter=counter), self.assertRaisesRegex(SystemExit, "scroll"):
                self.check(**{counter: 1})

    def test_no_nonzero_allowances_in_any_profile(self):
        self.budget.write_text(self.header + "widgets,Card,2\n")
        with self.assertRaisesRegex(SystemExit, "invalid allocation budget"):
            self.check()

    def test_missing_duplicate_and_unsampled_widgets(self):
        for values in (dict(samples=0), dict(component="New")):
            with self.assertRaisesRegex(SystemExit, "scroll"):
                self.check(**values)
        self.budget.write_text(self.header + "widgets,Card,0\nwidgets,Other,0\n")
        with self.assertRaisesRegex(SystemExit, "Missing component.*Other"):
            self.check()
        self.budget.write_text(self.header + "widgets,Card,0\n" * 2)
        with self.assertRaisesRegex(SystemExit, "Duplicate"):
            self.check()

    def test_sample_counts_must_be_unique_and_plausible(self):
        for count, wide, copies in [(0, 0, 1), (10, 11, 1), (10, 10, 2)]:
            fields = {k: 0 for k in run.FIELDS[3:]}
            fields.update(samples=count, samples_400x120=wide)
            line = "RSTUI_SAMPLE,draw,0," + ",".join(map(str, fields.values()))
            with redirect_stdout(StringIO()), self.assertRaisesRegex(SystemExit, "sample counts"):
                run.save_samples("\n".join([line] * copies), [("core", "Terminal::draw")],
                                 self.path, False, False, True)

    def test_each_pointer_query_has_its_own_sample_and_zero_budget(self):
        names = []
        code = targets.inject("widgets", "WeekView", names)
        self.assertEqual(code.count("probe::begin("), 4)
        self.assertEqual(len(set(names)), 4)
        self.assertTrue({name for _, name in names} <= targets.inventory())
        lines = []
        for i in range(len(names)):
            fields = {k: 0 for k in run.FIELDS[3:]}
            fields.update(samples=20, samples_400x120=20)
            lines.append(f"RSTUI_SAMPLE,week,{i}," + ",".join(map(str, fields.values())))
        with redirect_stdout(StringIO()):
            def check(items):
                run.save_samples("\n".join(items), names, self.path, True, False, True, pointers=True)

            check(lines)
            with self.assertRaises(SystemExit):
                check(lines[:-1])
            with self.assertRaisesRegex(SystemExit, "1 reallocations"):
                check(lines[:-1] + [lines[-1][:-1] + "1"])

    def test_wide_check_requires_a_real_full_size_draw_for_each_component(self):
        # A wide parent still needs the child to have been exercised at
        # least once on a 400x120 buffer, including detached child buffers.
        names = [("core", "Terminal::draw"), ("widgets", "Card")]
        lines = []
        for i in range(len(names)):
            fields = {k: 0 for k in run.FIELDS[3:]}
            fields.update(samples=20, samples_400x120=20 if i == 0 else 0)
            lines.append(f"RSTUI_SAMPLE,draw,{i}," + ",".join(map(str, fields.values())))
        with redirect_stdout(StringIO()), self.assertRaises(SystemExit):
            run.save_samples("\n".join(lines), names, self.path, False, False, True)


class TimingTests(unittest.TestCase):
    def check(self, *samples):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "fixture.csv"
            with path.open("w", newline="") as stream:
                writer = csv.DictWriter(stream, run.FIELDS)
                writer.writeheader()
                for count, total, tail in samples:
                    writer.writerow(dict(fixture="draw", component="Card",
                                         samples_400x120=count,
                                         total_ns_400x120=total,
                                         p99_ns_400x120=tail))
            with redirect_stdout(StringIO()):
                run.check_frame_times(path)

    def test_summary_reports_the_slowest_fixtures_independently(self):
        with tempfile.TemporaryDirectory() as folder:
            source = Path(folder) / "samples.csv"
            report = Path(folder) / "report.csv"
            with source.open("w", newline="") as stream:
                writer = csv.DictWriter(stream, run.FIELDS)
                writer.writeheader()
                for fixture, n, total, tail in [
                        ("large", 100, 50_000_000, 700_000),
                        ("tail", 200, 70_000_000, 900_000),
                        ("narrow", 0, 0, 0)]:
                    writer.writerow(dict(fixture=fixture, crate="widgets", component="Card",
                                         max_calls=0, allocated_bytes=0, deallocations=0, reallocations=0, samples_400x120=n,
                                         total_ns_400x120=total, p99_ns_400x120=tail,
                                         max_ns_400x120=2_000_000 if n == 100 else tail,
                                         over_1ms_400x120=int(n == 100)))
            with self.assertRaisesRegex(SystemExit, "separate paths"):
                run.write_summary(source, source)
            with redirect_stdout(StringIO()):
                run.write_summary(source, report)
            with report.open() as stream:
                row, = csv.DictReader(stream)
            self.assertEqual(row["mean_fixture"], "large")
            self.assertEqual(row["slowest_mean_us"], "500.000")
            self.assertEqual(row["min_calls_per_second"], "2000")
            self.assertEqual(row["p99_fixture"], "tail")
            self.assertEqual(row["highest_p99_us"], "900.000")
            self.assertEqual(row["fixtures"], "2")
            self.assertEqual(row["over_1ms_400x120"], "1")
            self.assertEqual(row["max_us"], "2000.000")
            self.assertEqual(row["max_fixture"], "large")
            self.assertEqual(row["samples_400x120"], "300")

    def test_budget_boundaries(self):
        self.check((0, 0, 0), (100, 99_999_999, 1_000_000))
        for row in [(0, 0, 0), (99, 10_000, 500), (100, 100_000_000, 1_000_000),
                    (100, 50_000_000, 1_000_001)]:
            with self.subTest(row=row), self.assertRaises(SystemExit):
                self.check(row)

    def test_refuses_to_average_a_slow_fixture_into_faster_ones(self):
        with self.assertRaisesRegex(SystemExit, "draw / Card"):
            self.check((200, 20_000_000, 200_000), (100, 200_000_000, 2_000_000))


if __name__ == "__main__":
    unittest.main()
