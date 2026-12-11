# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Tests of the profiling suite's readers and charts, on small made-up inputs."""

import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from suite import callgrind, compile, dhat, report, svg, times  # noqa: E402
from suite.build import workspace  # noqa: E402
from suite.summary import Summary, assemble, display, look_here  # noqa: E402

CALLGRIND: str = """# callgrind format
version: 1
positions: instr line
events: Ir Dr Dw I1mr D1mr D1mw ILmr DLmr DLmw Bc Bcm Bi Bim
ob=(1) /bin/harness
fl=(1) /work/crates/lithia/src/protocol/propagate.rs
fn=(1) lithia::protocol::propagate::release_children
0x1000 10 100 0 0 1 2 0 0 0 0 5 1 0 0
+4 11 50 0 0 0 0 0 0 1 0 0 0 0 0
fi=(2) /work/crates/lithia/src/graph/epoch.rs
+4 3 20
fn=(2) main
0x2000 1 7
cfn=(1)
calls=1 0x1000 10
* * 170
"""


class CallgrindTest(unittest.TestCase):
    def test_reads_events_files_and_calls(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            path: Path = Path(scratch) / "x.cg"
            path.write_text(CALLGRIND, encoding="utf-8")
            costs: callgrind.Costs = callgrind.parse(path)
        release: list[float] = costs.sites[("lithia/src/protocol/propagate.rs", "lithia::protocol::propagate::release_children")]
        self.assertEqual(release[0], 150.0)
        self.assertEqual(release[1], 3.0)
        self.assertEqual(release[2], 1.0)
        self.assertEqual(release[3], 1.0)
        inlined: list[float] = costs.sites[("lithia/src/graph/epoch.rs", "lithia::protocol::propagate::release_children")]
        self.assertEqual(inlined[0], 20.0)
        self.assertEqual(costs.sites[("lithia/src/protocol/propagate.rs", "main")][0], 7.0)
        self.assertEqual(costs.calls[("main", "lithia::protocol::propagate::release_children")], 170.0)
        self.assertEqual(costs.executed[0x1004], 50)

    def test_shares_follow_callers(self) -> None:
        shares: dict[str, dict[str, float]] = callgrind.phase_shares(
            {"helper", "lithia::protocol::propagate::release_children", "lithia::exec::fast_path::run_as"},
            {("lithia::protocol::propagate::release_children", "helper"): 30.0,
             ("lithia::exec::fast_path::run_as", "helper"): 10.0})
        self.assertAlmostEqual(shares["helper"]["releases and decide"], 0.75)
        self.assertAlmostEqual(shares["helper"]["fast path and run tasks"], 0.25)


class DhatTest(unittest.TestCase):
    def test_charges_the_first_lithia_function(self) -> None:
        document: dict[str, object] = {
            "ftbl": ["[root]", "0x1: malloc (in /lib/vgpreload.so)", "0x2: alloc (library/alloc/src/alloc.rs:101)",
                     "0x3: <smallvec::SmallVec<[u8; 2]>>::try_grow (src/lib.rs:1)",
                     "0x4: <lithia::graph::epoch::held::Held>::append (epoch.rs:152)",
                     "0x5: lithia::exec::fast_path::close_later (fast_path.rs:453)"],
            "pps": [{"tb": 64, "tbk": 2, "fs": [1, 2, 3, 4, 5]}, {"tb": 8, "tbk": 1, "fs": [1, 2]}],
        }
        with tempfile.TemporaryDirectory() as scratch:
            path: Path = Path(scratch) / "x.dhat"
            path.write_text(json.dumps(document), encoding="utf-8")
            found: dict[str, tuple[int, int]] = dhat.sites(path)
        self.assertEqual(found["<lithia::graph::epoch::held::Held>::append (epoch.rs:152)"], (2, 64))
        self.assertEqual(found["outside lithia"], (1, 8))


class CompileTest(unittest.TestCase):
    def test_probe_and_timings(self) -> None:
        text: str = compile.source("derived", 12)
        self.assertEqual(text.count("pub fn unit_"), 2)
        self.assertEqual(text.count("node!(|s| *s.get() + "), 12)
        self.assertNotIn("+ 12)", text)
        self.assertEqual(compile.source(None, 12).count("node!("), 8)
        output: str = ("time:   0.120; rss:   41MB ->   53MB (  +12MB)\tmacro_expand_crate\n"
                       "time:   0.300; rss:   58MB ->   70MB (  +12MB)\ttype_check_crate\n"
                       "macro-stats node!                             12      2_340      195.0     14_000     1_166.7\n")
        passes, macros = compile.timings(output)
        self.assertEqual(passes, {"expand": 0.12, "type check": 0.3})
        self.assertEqual(macros["node!"], (12, 2340, 14000))


class TimesTest(unittest.TestCase):
    def test_one_runner_alternates_the_cases(self) -> None:
        order: list[tuple[int, str, int]] = times.schedule(1, ["a", "b"], [1, 2], 2)
        self.assertEqual(order, [(0, "a", 1), (0, "b", 1), (0, "a", 2), (0, "b", 2),
                                 (0, "b", 1), (0, "a", 1), (0, "b", 2), (0, "a", 2)])

    def test_two_runners_take_turns_on_each_run(self) -> None:
        order: list[tuple[int, str, int]] = times.schedule(2, ["a", "b", "c"], [1, 4], 3)
        self.assertEqual(len(order), 2 * 3 * 2 * 3)
        pairs: list[tuple[tuple[int, str, int], tuple[int, str, int]]] = list(zip(order[::2], order[1::2]))
        for first, second in pairs:
            self.assertEqual(first[1:], second[1:])
            self.assertNotEqual(first[0], second[0])
        per_repeat: int = len(pairs) // 3
        self.assertEqual([pairs[r * per_repeat][0][0] for r in range(3)], [0, 1, 0])
        for runner in (0, 1):
            for case in ("a", "b", "c"):
                for n in (1, 4):
                    self.assertEqual(order.count((runner, case, n)), 3)

    def test_combine_keeps_the_widest_range(self) -> None:
        samples: list[times.Figures] = [
            {"median_ns": 10.0, "min_ns": 8.0, "max_ns": 14.0, "p99_ns": 13.0, "allocations": 2.0, "bytes": 64.0},
            {"median_ns": 12.0, "min_ns": 9.0, "max_ns": 20.0, "p99_ns": 19.0, "allocations": 2.0, "bytes": 64.0},
            {"median_ns": 11.0, "min_ns": 7.0, "max_ns": 15.0, "p99_ns": 14.0, "allocations": 3.0, "bytes": 96.0},
        ]
        combined: times.Figures = times.combine(samples)
        self.assertEqual((combined["median_ns"], combined["min_ns"], combined["max_ns"]), (11.0, 7.0, 20.0))
        self.assertEqual((combined["p99_ns"], combined["allocations"], combined["bytes"]), (14.0, 2.0, 64.0))


def timed_summary(label: str, commit: str, beside: str | None, low: float, median: float, high: float) -> Summary:
    """A summary with only times, as `--stages times` writes it."""
    meta: dict[str, object] = {"label": label, "commit": commit, "machine": "m"}
    if beside is not None:
        meta["interleaved_with"] = beside
    figures: dict[str, float] = {"median_ns": median, "min_ns": low, "max_ns": high, "allocations": 1.0}
    return {"meta": meta, "cases": {"deep": {"times": {"1": figures}}, "broad": {"times": {"1": figures}}}}


class DiffTest(unittest.TestCase):
    def test_interleaved_times_and_noise(self) -> None:
        base: Summary = timed_summary("base", "aaa", "bbb", 90.0, 100.0, 110.0)
        overlapping: Summary = timed_summary("branch", "bbb", "aaa", 80.0, 95.0, 105.0)
        with tempfile.TemporaryDirectory() as scratch:
            table: str = report.write_diff(base, overlapping, Path(scratch))
            text: str = (Path(scratch) / "diff.md").read_text(encoding="utf-8")
        self.assertIn("| deep | ≈0.95× | 1.0 → 1.0 |", table)
        self.assertNotIn("instructions", table)
        self.assertIn("timed together", text)
        faster: Summary = timed_summary("branch", "ccc", "aaa", 60.0, 70.0, 80.0)
        with tempfile.TemporaryDirectory() as scratch:
            table = report.write_diff(base, faster, Path(scratch))
            text = (Path(scratch) / "diff.md").read_text(encoding="utf-8")
        self.assertIn("| deep | 0.70× |", table)
        self.assertIn("timed separately", text)


class BuildTest(unittest.TestCase):
    def test_workspace_points_at_the_engine(self) -> None:
        manifest: str = workspace(Path("/engines/abc"))
        self.assertIn('members = ["bench"]', manifest)
        self.assertIn('lithia = { package = "lithia-core", path = "/engines/abc/crates/lithia" }', manifest)
        self.assertNotIn('path = "crates/', manifest)
        self.assertIn("[workspace.lints.rust]", manifest)


class NamesTest(unittest.TestCase):
    def test_display_names(self) -> None:
        self.assertEqual(display("<lithia::graph::node::Node<u64>>::read"), "Node::read")
        self.assertEqual(display("<alloc::vec::drain::Drain<alloc::sync::Arc<dyn lithia::graph::node::AnyNode>>"
                                 " as core::ops::drop::Drop>::drop"), "Drain::drop")
        self.assertEqual(display("lithia::context::entered::<u8, u16>"), "context::entered")
        self.assertEqual(display("lithia_bench::workloads::sub_nodes::store::<32>::{closure#0}"), "store::{closure#0}")


class ReportTest(unittest.TestCase):
    def test_charts_and_summary(self) -> None:
        chart: str = svg.heatmap(["a", "b"], ["x", "y"], [[0.2, None], [0.0, 0.4]], 0.4, lambda v: f"{v:.0%}",
                                 [["1", "2"], ["3", "4"]], label="test")
        self.assertIn('class="c6"', chart)
        self.assertIn('class="none"', chart)
        self.assertIn("<g class=\"viz\">", svg.standalone(chart))
        trace: dict[str, object] = {
            "totals": {"instructions": 100.0, "l1_misses": 1.0, "last_level_misses": 0.0, "mispredicted": 1.0, "locked": 10.0},
            "phases": {"releases and decide": {"instructions": 60.0, "l1_misses": 1.0, "last_level_misses": 0.0,
                                               "mispredicted": 1.0, "locked": 9.0}},
            "kinds": {},
            "functions": {"lithia::protocol::propagate::release_children": {
                "instructions": 60.0, "l1_misses": 1.0, "last_level_misses": 0.0, "mispredicted": 1.0, "locked": 9.0}},
        }
        summary: dict[str, object] = assemble({"label": "t", "binary": "/home/someone/bin/runner"},
                                              {"deep": {"trace": trace, "times": {"1": {"median_ns": 50.0}}}})
        self.assertEqual(summary["meta"], {"label": "t"})
        derived: dict[str, object] = summary["derived"]  # type: ignore[assignment]
        self.assertAlmostEqual(derived["phases"]["releases and decide"]["instructions"], 0.6)  # type: ignore[index]
        self.assertEqual(derived["functions"][0]["name"], "propagate::release_children")  # type: ignore[index]
        self.assertEqual(derived["per_case"]["deep"]["instructions_per_ns"], 2.0)  # type: ignore[index]

    def test_findings_keep_case_names(self) -> None:
        sites: dict[str, dict[str, float]] = {"lithia::graph::node::Node<u64>::new (graph/node.rs:10)": {"allocations": 9.0},
                                              "other (x.rs:1)": {"allocations": 1.0}}
        cases: dict[str, object] = {"deep": {"times": {"1": {"median_ns": 50.0}}, "allocations": sites}}
        phases: dict[str, dict[str, float]] = {"run start": {"instructions": 0.5, "locked": 0.1}}
        lines: list[str] = look_here(cases, phases, [])  # type: ignore[arg-type]
        self.assertTrue(lines[0].startswith("Largest phases"), lines)
        self.assertTrue(lines[-1].startswith("deep: 9.0 of its 10.0 allocations"), lines)


class HarnessTest(unittest.TestCase):
    def test_runs_sharing_work_touch_it_only_under_the_lock(self) -> None:
        import contextlib
        import shutil
        import subprocess
        from collections.abc import Iterator
        from typing import Any
        from unittest import mock

        from suite import build

        holding: list[bool] = [False]
        outside: list[str] = []

        @contextlib.contextmanager
        def held(lock: Path | None) -> Iterator[None]:
            holding[0] = True
            try:
                yield
            finally:
                holding[0] = False

        def watched(name: str, real: Any) -> Any:
            def call(*args: Any, **kwargs: Any) -> Any:
                if not holding[0]:
                    outside.append(name)
                return real(*args, **kwargs)
            return call

        def built(*args: Any, **kwargs: Any) -> subprocess.CompletedProcess[bytes]:
            if not holding[0]:
                outside.append("cargo")
            work.joinpath("build", "release").mkdir(parents=True, exist_ok=True)
            work.joinpath("build", "release", f"lithia-bench{build.EXE}").write_bytes(b"runner")
            return subprocess.CompletedProcess([], 0)

        with tempfile.TemporaryDirectory() as temp:
            work: Path = Path(temp) / "work"
            dest: Path = Path(temp) / "out" / "bin"
            with mock.patch.object(build, "held", held), \
                    mock.patch.object(subprocess, "run", built), \
                    mock.patch.object(shutil, "rmtree", watched("rmtree", shutil.rmtree)), \
                    mock.patch.object(shutil, "copytree", watched("copytree", shutil.copytree)), \
                    mock.patch.object(shutil, "copy2", watched("copy2", shutil.copy2)):
                binary: Path = build.harness(build.ROOT, "against-base", work, False, None, dest)
            self.assertEqual(outside, [])
            self.assertEqual(binary.parent, dest)
            self.assertEqual(binary.read_bytes(), b"runner")


if __name__ == "__main__":
    unittest.main()
