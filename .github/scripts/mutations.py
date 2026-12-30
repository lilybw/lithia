#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""Applies each hand-picked mutation to a copy of the workspace and checks that the test named for it
fails (docs/VERIFICATION.md, Mutations). The working tree is never changed.

The copy is kept beside the builds, in `src` of the target directory (`LITHIA_MUTATIONS_TARGET`, else
`target/mutations`), and each run rewrites in it only the files whose bytes differ from the working tree's.
A file's time in the copy is therefore the time it last changed there, by an edit or by a mutation applied
or taken back, which is what cargo compares its builds with: a build of an earlier mutation is never
taken for a build of the code as it stands.

Usage: mutations.py [--list | --check] [--part K/N] [ID ...]. Exits 1 if a mutation that should be caught is not.
`--part K/N` takes the K-th of N parts of them, every N-th mutation.

`--check` only looks for each mutation's code and test. `--compiles [--all | ID ...]` makes each mutation and runs
`cargo check` on the crates it edits, with no tests run, and exits 1 if one does not compile: the ones given, every one
with `--all`, and else each in a file that differs from the merge base with `origin/research-and-development`, and each
whose entry in this script does.
"""

from __future__ import annotations

import ast
import fcntl
import os
import re
import shutil
import subprocess
import sys
import tomllib
from collections.abc import Iterator
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path

ROOT: Path = Path(__file__).resolve().parents[2]
LOOM: dict[str, str] = {"RUSTFLAGS": "--cfg lithia_loom", "LOOM_MAX_PREEMPTIONS": "3"}
# What `--compiles` with no id takes a file's change against.
DEVELOPMENT_BRANCH: str = "origin/research-and-development"
# How long a mutation's build and test may take, in seconds: a loom model explores for minutes, any other test ends at once.
LIMIT_LOOM: int = 3600
LIMIT: int = 900
NOT_FOUND: str = "STALE: the code to mutate is not found exactly once"


@dataclass(frozen=True)
class Mutation:
    id: str
    what: str
    file: str
    old: str
    new: str
    # The test that must fail: (cargo test arguments, name filter); loom tests run under the loom cfg.
    suite: str
    test: str
    caught: bool = True
    # Further replacements in the same file, for a rule its code states in two places, made after (old, new).
    more: tuple[tuple[str, str], ...] = ()
    # Replacements in other files, each (file, old, new), for a rule several places keep between them.
    elsewhere: tuple[tuple[str, str, str], ...] = ()

    def edits(self) -> dict[str, list[tuple[str, str]]]:
        """Every replacement the mutation makes, by file."""
        by_file: dict[str, list[tuple[str, str]]] = {self.file: [(self.old, self.new), *self.more]}
        for file, old, new in self.elsewhere:
            by_file.setdefault(file, []).append((old, new))
        return by_file


MUTATIONS: list[Mutation] = [
    Mutation(
        "W1", "A parent framed again before its release arrived counted once", "crates/lithia/src/engine/protocol/propagate.rs",
        "            entry.owed_releases.add(index);\n"
        "            entry.due.remove(RunReason::RUNNABLE);",
        "            entry.owed_releases.ensure(index);\n"
        "            entry.due.remove(RunReason::RUNNABLE);",
        "loom", "two_runs_write_one_source_in_one_propagation_window",
    ),
    Mutation(
        "W2", "A superseded run's published first item not carried to its successor", "crates/lithia/src/engine/protocol/lifecycle.rs",
        "            carry_published(node, control, handed_over);\n",
        "            let _ = (node, control, handed_over);\n",
        "loom", "a_change_published_before_a_supersede_reaches_the_children",
    ),
    Mutation(
        "E11", "A superseded run's first poll dropping the state it stabilized, so its readers keep the one before "
        "(spec §7.3 item 4, §7.6)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "        let handed_over: Stamp = own_stamp.max(stabilized);\n",
        "        let handed_over: Stamp = own_stamp;\n",
        "edge", "a_reader_of_a_state_sees_ready_though_the_run_that_stabilized_it_was_superseded_as_it_suspended",
    ),
    Mutation(
        "W3", "A written node's release reaching every subscriber it has at release time, not those its framing "
        "counted, the readers of the sub-nodes it changed, so a reader of another sub-node is released too (spec §7.6)",
        "crates/lithia/src/engine/protocol/deliver.rs",
        "        for ((node, stamp, _), since) in writes.iter().zip(&since) {\n            let (readers, framed): (Readers, bool) = counted.next().unwrap_or_default();\n",
        "        for ((node, stamp, _), since) in writes.iter().zip(&since) {\n            let (_, framed): (Readers, bool) = counted.next().unwrap_or_default();\n"
        "            let readers: Readers = node.scheduling().readers(&SubNodesChanged::Every);\n",
        "edge", "a_write_to_one_sub_node_does_not_wait_for_a_reader_of_another",
    ),
    Mutation(
        "W4", "A `batches: WHOLE` node never running past its bound", "crates/lithia/src/engine/protocol/propagate.rs",
        "        if sched.body_run_state().whole_deferred >= WHOLE_PROPAGATION_WINDOWS_BOUND {\n",
        "        if sched.body_run_state().whole_deferred >= u32::MAX {\n",
        "edge", "a_whole_batches_join_runs_once_input_has_kept_it_waiting_too_long",
    ),
    Mutation(
        "F1", "The fast path keeping runs of another runtime", "crates/lithia/src/engine/exec/fast_path.rs",
        "    open.is_some() && open == node\n",
        "    open.is_some() || open == node\n",
        "edge", "bodies_run_on_their_own_runtime_on_the_fast_path_too",
    ),
    Mutation(
        "F2", "Runs left past a task's budget dropped instead of handed on", "crates/lithia/src/engine/exec/fast_path.rs",
        "    spawn_runner(runtime, Runner { runtime: key, queue: left });\n",
        "    let _: (Option<tokio::runtime::Handle>, VecDeque<WeakNodeRef>) = (runtime, left);\n",
        "edge", "a_wide_fan_out_runs_every_child_once_per_write",
    ),
    Mutation(
        "F3", "A runner task dropped before its poll dropping its runs", "crates/lithia/src/engine/exec/fast_path.rs",
        "        for weak in self.queue.drain(..) {\n            if let Some(node) = weak.upgrade() {\n"
        "                node.spawn_run();\n            }\n        }\n",
        "        self.queue.clear();\n",
        "edge", "ready_runs_packed_for_a_runtime_that_shuts_down_fail_like_runs",
    ),
    Mutation(
        "F7", "A flush dropped across a yield dropping the runs it keeps", "crates/lithia/src/engine/exec/fast_path.rs",
        "        spawn_each_held(&mut self.held);\n",
        "        self.held.clear();\n",
        "edge", "a_flush_yields_once_its_budget_is_spent_and_keeps_its_runs",
    ),
    Mutation(
        "F4", "Tokens of one propagation window closed together counted as one", "crates/lithia/src/engine/graph/propagation_window.rs",
        "        window.close_tokens(count as usize);\n",
        "        window.close_tokens(1);\n",
        "deep_chain", "",
    ),
    Mutation(
        "F5", "The share a task keeps packed into a runner task as well (equivalent: still runs once)",
        "crates/lithia/src/engine/exec/fast_path.rs",
        "    if keep(&nodes[..share]) {\n        nodes.drain(..share);\n    }\n",
        "    let _ = keep(&nodes[..share]);\n",
        "edge", "", caught=False,
    ),
    Mutation(
        "S1", "A rise from zero that never settles its node", "crates/lithia/src/engine/lifetime/support/rise.rs",
        "                    rise(&[node()]);\n",
        "",
        "edge", "an_anchor_that_returns_holds_again_what_support_let_go_of",
    ),
    Mutation(
        "S2", "A writer that spreads no mark up, so no fall on its loop makes a candidate",
        "crates/lithia/src/engine/lifetime/support/edges.rs",
        "    spread(node, UPSTREAM_OF_WRITER, UPSTREAM_OF_WRITER_DONE, &mut seen);\n",
        "",
        "validation", "case_as_move_bodies_take_internal_handles",
    ),
    Mutation(
        "S3", "A fall that leaves a looped node supported never making it a candidate",
        "crates/lithia/src/engine/lifetime/support/counts.rs",
        "    !claimed\n        && fell\n",
        "    !claimed\n        && false\n        && fell\n",
        "validation", "case_as_move_bodies_take_internal_handles",
    ),
    Mutation(
        "S4", "A scoped node still counting its in-edges", "crates/lithia/src/engine/lifetime/support/counts.rs",
        "    let live: bool = anchored || (!scoped && !blocked && support_edges_of(node) > 0);\n",
        "    let live: bool = anchored || (!blocked && support_edges_of(node) > 0);\n",
        "edge", "a_scoped_writer_without_handles_supports_none_of_its_targets",
    ),
    Mutation(
        "S5", "A node support let go of started once more by a write its ending run's task keeps it alive for: only one "
        "its creator let go of declines (spec §7.2)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "            } else if standing == Standing::Free && !support::counts::is_reached(node.as_node(), sched) {\n",
        "            } else if standing == Standing::Free && node.lifetime().creator().is_some()\n"
        "                && !support::counts::is_reached(node.as_node(), sched) {\n",
        "loom", "a_write_meets_the_ending_run_of_a_node_support_let_go_of",
    ),
    Mutation(
        "S6", "The run a node declined lost as something reaches it again, so its value stays behind its inputs "
        "(spec §7.2)",
        "crates/lithia/src/engine/lifetime/support/counts.rs",
        "|runs: &RunSchedule| runs.owes_a_run) || !is_reached(node, sched)",
        "|runs: &RunSchedule| runs.owes_a_run) || is_reached(node, sched)",
        "loom", "an_anchor_returns",
    ),
    Mutation(
        "S7", "`settled` returning while the task that ended a run still holds its node (spec §11.3)",
        "crates/lithia/src/engine/graph/scheduling/mod.rs",
        "            || self.has_entries()\n            || self.run_tasks_holding.any())\n",
        "            || self.has_entries())\n",
        "edge", "settled_waits_until_an_ending_run_has_let_go_of_its_node",
    ),
    Mutation(
        "S8", "A run that starts leaving the node owing the one it declined, which a second anchor brings again "
        "(spec §7.2)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "                sched.body_run_state().owes_a_run = false;\n",
        "",
        "loom", "an_anchor_returns_to_a_node_that_owes_a_run_beside_a_write",
    ),
    Mutation(
        "S9", "A body's capture of a reader keeping the reader it was cloned from too, which anchors the node for as "
        "long as a body holds it (spec §3.4)",
        "crates/lithia/src/api/handle/readers.rs",
        "        if !captured {\n            self.keep();\n        }\n",
        "        self.keep();\n",
        "edge", "a_captured_reader_does_not_keep_the_one_it_was_cloned_from",
    ),
    Mutation(
        "K1", "A write stopping a block without waking it", "crates/lithia/src/engine/protocol/lifecycle.rs",
        "        diag::DiagnosticAfterUnlock::Superseded { site: node.identity().site, run: control.id() }.emit();\n"
        "        control.wake();\n",
        "        diag::DiagnosticAfterUnlock::Superseded { site: node.identity().site, run: control.id() }.emit();\n",
        "loom", "a_write_wakes_the_parked_block_it_stops",
    ),
    Mutation(
        "K2", "Disposal retiring a run without waking it", "crates/lithia/src/engine/protocol/lifecycle.rs",
        "    if let Some(control) = control {\n"
        "        control.cancel();\n"
        "        control.wake();\n"
        "    }\n"
        "    drain(&mut work);\n",
        "    if let Some(control) = control {\n"
        "        control.cancel();\n"
        "    }\n"
        "    drain(&mut work);\n",
        "loom", "disposal_wakes_a_parked_run",
    ),
    Mutation(
        "K3", "A freed node cancelling its run without waking it", "crates/lithia/src/engine/lifetime/teardown.rs",
        "            slot.control.cancel();\n"
        "            slot.control.wake();\n",
        "            slot.control.cancel();\n",
        "loom", "freeing_a_node_wakes_its_parked_run",
    ),
    Mutation(
        "K4", "A block a keyed refresh stopped ending as a completed run, its node `Ready` before the new block delivers",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "        if !is_overtaken(node.scheduling(), slot.id) {\n",
        "        {\n",
        "lib", "a_run_its_node_has_moved_past_ends_with_its_node_still_pending",
    ),
    Mutation(
        "K5", "A block replaced within its first poll showing `Pending` as it stops, before the new block "
        "suspends (spec §7.3 item 4, §8)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "        if !is_overtaken(node.scheduling(), slot.id) {\n",
        "        if is_overtaken(node.scheduling(), slot.id) {\n"
        "            node.visible_state().show_pending();\n"
        "        } else {\n",
        "lib", "a_run_its_node_has_moved_past_ends_with_its_node_still_pending",
    ),
    Mutation(
        "K17", "A run superseded in its first poll showing `Pending` as that suspends, before its successor "
        "decides (spec §7.3 item 4, §7.6)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "                if !superseded && !is_overtaken(node.scheduling(), control.id()) {\n",
        "                if (!superseded && !is_overtaken(node.scheduling(), control.id())) || true {\n",
        "edge", "a_run_superseded_as_it_first_suspends_shows_no_reader_its_pending",
    ),
    Mutation(
        "K18", "A block replaced in its first poll, but not cancelled yet, showing `Pending` as that suspends "
        "(spec §7.3 item 4, §8)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "                if !superseded && !is_overtaken(node.scheduling(), control.id()) {\n",
        "                if !superseded {\n",
        "lib", "a_run_superseded_within_its_first_poll_stabilizes_nothing_until_its_successor_decides",
    ),
    Mutation(
        "K10", "A run's passing `Pending` stabilized as `Ready`, with the error the node had (spec §7.6)",
        "crates/lithia/src/engine/graph/flicker.rs",
        "        (bits & phase::STABILIZED_PENDING != 0).then_some(Stabilized::PENDING)\n",
        "        Some(if bits & phase::STABILIZED_PENDING != 0 { Stabilized::PENDING } else { Stabilized::READY })\n",
        "edge", "a_failed_node_stays_failed_while_its_rerun_is_in_its_first_poll",
    ),
    Mutation(
        "K14", "A cut rerun seeded for the block a keyed refresh brought after the one refused, and leaving it what "
        "that one's rerun was to leave alone (spec §7.4, §8)",
        "crates/lithia/src/engine/graph/async_block.rs",
        "held.block.code.is_some() && current_run.load(Ordering::SeqCst) == refused;\n",
        "held.block.code.is_some() && current_run.load(Ordering::SeqCst) >= refused;\n",
        "lib", "a_cut_rerun_that_comes_once_its_block_was_replaced_starts_nothing_and_leaves_nothing",
    ),
    Mutation(
        "K19", "A cut rerun seeded for a block that has started, which runs once (spec §7.4, §8)",
        "crates/lithia/src/engine/graph/async_block.rs",
        "held.block.code.is_some() && current_run.load(Ordering::SeqCst) == refused;\n",
        "current_run.load(Ordering::SeqCst) == refused;\n",
        "lib", "a_cut_rerun_that_comes_once_its_block_was_replaced_starts_nothing_and_leaves_nothing",
    ),
    Mutation(
        "K23", "A keyed refresh of an async source whose replaced block still runs as the new block's values are written, so "
        "what it emits lands over them (spec §3.7 rule 3, §10.1)",
        "crates/lithia/src/engine/graph/async_block.rs",
        "        for output in node.outputs() {\n",
        "        for output in node.outputs().iter().take(0) {\n",
        "loom", "what_a_replaced_block_emits_lands_over_nothing_the_new_one_did",
    ),
    Mutation(
        "K21", "A cut rerun seeded for a block that is either unstarted or the one refused, so the block a keyed refresh "
        "brought leaves alone what an earlier one was refused for (spec §7.4, §8)",
        "crates/lithia/src/engine/graph/async_block.rs",
        "held.block.code.is_some() && current_run.load(Ordering::SeqCst) == refused;\n",
        "held.block.code.is_some() || current_run.load(Ordering::SeqCst) == refused;\n",
        "loom", "a_refresh_racing_the_cut_rerun_of_a_refused_block_brings_one_that_lands_with_its_writes",
    ),
    Mutation(
        "K22", "What a cut rerun leaves alone tied to no block: left whatever the block has done since, and handed on to "
        "the next one, whose writes there are lost (spec §7.4, §8)",
        "crates/lithia/src/engine/graph/async_block.rs",
        "held.block.code.is_some() && current_run.load(Ordering::SeqCst) == refused;\n",
        "true || current_run.load(Ordering::SeqCst) == refused;\n",
        "loom", "costs_the_next_block_no_write",
        more=((
            "        std::mem::replace(&mut self.block, next)\n",
            "        let left_alone: PropagationWindows = std::mem::take(&mut self.block.left_alone);\n"
            "        std::mem::replace(&mut self.block, CurrentBlock { left_alone, ..next })\n",
        ),),
    ),
    Mutation(
        "K16", "What a cut rerun was to leave alone kept when its node's parents fail it instead, and taken by the "
        "node's next run, whose writes there are lost (spec §7.4, §9.2)",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "        work.cut_rerun_windows.append(&mut creations.cut_rerun_windows);\n",
        "        let _ = creations;\n",
        "edge", "what_a_cut_rerun_its_parents_failed_was_to_leave_alone_is_no_later_runs",
    ),
    Mutation(
        "K6", "A refresh delivered after its block started superseding that block's run, whose item is lost",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "        node.has_unstarted_block()\n",
        "        true\n",
        "edge", "a_block_started_before_its_refresh_is_delivered_runs_once_and_delivers",
    ),
    Mutation(
        "K7", "A stalled writer stopping the block a keyed refresh started since its write",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "        .filter(|slot: &&RunSlot| is_overtaken(node.scheduling(), slot.id) && !slot.control.is_cancelled())\n",
        "        .filter(|slot: &&RunSlot| !slot.control.is_cancelled())\n",
        "edge", "a_stalled_writer_stops_only_the_block_its_write_overtook",
    ),
    Mutation(
        "K8", "A keyed refresh moving the run id apart from bringing the new block, past the run that took it",
        "crates/lithia/src/engine/graph/async_block.rs",
        "        let mut replaced: CurrentBlock<K> = in_place.replace(&node.scheduling().current_run, code);\n",
        "        let mut replaced: CurrentBlock<K> = std::mem::replace(&mut in_place.block, code);\n"
        "        drop(in_place);\n"
        "        node.scheduling().current_run.advance(Ordering::SeqCst);\n"
        "        let mut in_place: MutexGuard<'_, BlockAndComparator<K>> = self.lock();\n",
        "loom", "a_block_refreshed_as_its_run_starts_is_not_overtaken_by_its_own_refresh",
    ),
    Mutation(
        "K9", "A write leaving the block it overtook before its start to run",
        "crates/lithia/src/engine/graph/landing.rs",
        "    displaced.overtaken_block = in_place.replace(&node.scheduling().current_run, "
        "CurrentBlock::default());\n",
        "    let _: &mut BlockAndComparator<K> = &mut in_place;\n"
        "    node.scheduling().current_run.advance(Ordering::SeqCst);\n",
        "validation", "case_g",
    ),
    Mutation(
        "K20", "A write succeeding once it has let go of the block it replaced, so it clears the `Pending` of "
        "the block a refresh brought and a run started meanwhile (spec §7.3 item 5, §8)",
        "crates/lithia/src/engine/graph/landing.rs",
        "    succeed(displaced);\n",
        "    drop(in_place);\n"
        "    succeed(displaced);\n",
        "loom", "a_write_leaves_the_pending_of_the_block_that_came_after_it",
    ),
    Mutation(
        "W5", "A run failing after its release telling no child", "crates/lithia/src/engine/protocol/lifecycle.rs",
        "                let stabilizes: bool = (matches!(outcome, PollOutcome::Failed) || stabilized.is_some()) && !first;\n",
        "                let stabilizes: bool = !matches!(outcome, PollOutcome::Failed) && stabilized.is_some() && !first;\n",
        "edge", "a_failure_after_the_first_suspension_reaches_strict_children",
    ),
    Mutation(
        "W6", "An absorbed change settling beside a superseded run's handover",
        "crates/lithia/src/engine/graph/scheduling/run_slot.rs",
        "            None => self.handover.iter().any(|served: &ServedPropagationWindow| !served.released),\n",
        "            None => false,\n",
        "loom", "a_change_absorbed_by_a_superseded_run_waits_for_its_successor",
    ),
    Mutation(
        "W7", "A framing walk opening entries below a ghost", "crates/lithia/src/engine/protocol/propagate.rs",
        "        Some(_) if child.runs_no_more() || parent.sub_node_is_disposed(sub_node) => None,\n",
        "        Some(_) if child.runs_no_more() => None,\n",
        "loom", "a_write_frames_through_a_node_being_disposed",
    ),
    Mutation(
        "W8", "A shutdown not telling the children of the dropped run's propagation windows", "crates/lithia/src/engine/protocol/lifecycle.rs",
        "    if !ghost && !served.is_empty() {\n",
        "    if false && !served.is_empty() {\n",
        "edge", "a_runtime_shutting_down_fails_the_strict_children_of_its_runs",
    ),
    Mutation(
        "R1", "No fence between a count's change and the reads that decide whether to settle",
        "crates/lithia/src/engine/lifetime/support/counts.rs",
        "fn flags_lag_counts(node: &dyn AnyNode) -> bool {\n"
        "    crate::engine::sync::fence(Ordering::SeqCst);\n",
        "fn flags_lag_counts(node: &dyn AnyNode) -> bool {\n",
        "loom", "a_parent_and_its_child_drop_their_last_handles_at_once",
    ),
    Mutation(
        "R2", "A younger trial that meets an older one dropping its candidates", "crates/lithia/src/engine/lifetime/support/trial.rs",
        "                    Some(list) => list.extend(roots),\n",
        "                    Some(_) => drop(roots),\n",
        "loom", "a_younger_trial_hands_over_a_loop_beyond_the_older_one",
    ),
    Mutation(
        "R3", "A rise's walk that stops at what it raised, though a node it raised is marked",
        "crates/lithia/src/engine/lifetime/support/rise.rs",
        "            stack.append(&mut next);\n",
        "            next.clear();\n",
        "loom", "an_absorbed_rise_finishes_the_cascade_below_it",
    ),
    Mutation(
        "R4", "A rise's walk that goes below every supported node, marked or not", "crates/lithia/src/engine/lifetime/support/rise.rs",
        "            if flags_of(node.lifetime()) & (SUPPORTED | INFLIGHT) != SUPPORTED | INFLIGHT {\n",
        "            if flags_of(node.lifetime()) & SUPPORTED == 0 {\n",
        "edge", "a_temporary_anchor_on_a_supported_node_walks_little",
    ),
    Mutation(
        "R5", "A crossing up that leaves a node behind marking nothing", "crates/lithia/src/engine/lifetime/support/counts.rs",
        "            node.lifetime().support_flags.fetch_or(INFLIGHT, Ordering::SeqCst);\n",
        "",
        "loom", "an_absorbed_rise_finishes_the_cascade_below_it",
    ),
    # Survives: only a lift through a node below, on a third thread, meets a mark whose cascade still
    # lags, and a rise's own walk crosses what lags below the marks it meets; the TLA+ model's L34 is
    # caught only by the full MCReturnCounted.
    Mutation(
        "R6", "A mark lifted while a node below it lags", "crates/lithia/src/engine/lifetime/support/marks.rs",
        "            flags_of(after.lifetime()) & INFLIGHT == 0\n"
        "                && !(flags_of(after.lifetime()) & SUPPORTED == 0 && derive_support_flags_fenced(after.as_node()).0)\n",
        "            flags_of(after.lifetime()) & INFLIGHT == 0\n",
        "loom", "an_absorbed_rise_finishes_the_cascade_below_it", caught=False,
    ),
    Mutation(
        "D1", "Drops a closure's operations gathered running under its write lock",
        "crates/lithia/src/engine/lifetime/drops.rs",
        "    if crate::engine::context::in_closure() {\n",
        "    if false {\n",
        "edge", "a_drop_inside_an_update_closure_runs_once_its_write_lock_is_released",
    ),
    Mutation(
        "D2", "A plain source whose values have drop glue taking no runtime", "crates/lithia/src/expand/create.rs",
        "        || !crate::engine::lifetime::drops::drops_inline::<K>()\n",
        "",
        "edge", "plain_sources_drop_their_values_on_their_own_runtime",
    ),
    Mutation(
        "D3", "A freed host-node's output values left to drop with its record (spec §10.3)",
        "crates/lithia/src/engine/lifetime/teardown.rs",
        "                output.release_value(runtime.as_ref());\n",
        "",
        "edge", "an_output_of_a_freed_host_node",
    ),
    Mutation(
        "D4", "A freed host-node's output comparators left to drop with their cells (spec §10.3)",
        "crates/lithia/src/engine/lifetime/teardown.rs",
        "                output.release_comparator(runtime.as_ref());\n",
        "",
        "edge", "host_nodes_output_comparator",
    ),
    Mutation(
        "D5", "A disposed node's last item not read by the runs that keep it (spec §10.5)",
        "crates/lithia/src/engine/lifetime/last_item.rs",
        "|lost: &LostParents| lost.kept(id).is_some()",
        "|lost: &LostParents| false && lost.kept(id).is_some()",
        "edge", "the_last_change_before_a_disposal_reaches_every_child",
    ),
    Mutation(
        "D6", "A node at rest letting go of a chain below it that the last change of a disposed parent is still "
        "under way in (spec §10.5)",
        "crates/lithia/src/engine/lifetime/last_item.rs",
        "    if seen.keeps > 0 {\n"
        "        hold_what_is_under_way_below(reader);\n"
        "    }\n",
        "",
        "edge", "an_unheld_chain_passes_the_last_change_on_from_wherever_it_is",
    ),
    Mutation(
        "D7", "The same as the node comes to rest itself (spec §10.5)",
        "crates/lithia/src/engine/lifetime/last_item.rs",
        "        hold_what_is_under_way_below(node);\n"
        "    }\n"
        "    kept.release(node);\n",
        "    }\n"
        "    kept.release(node);\n",
        "loom", "a_chain_nothing_holds_runs_on_the_last_change_and_is_freed",
    ),
    Mutation(
        "D8", "A constant that leaves its children no constants (spec §10.5)",
        "crates/lithia/src/engine/lifetime/constant.rs",
        "        last_item::come_to_rest(&reader);\n",
        "",
        "edge", "a_chain_at_rest_is_constant_at_once_all_the_way_down",
    ),
    Mutation(
        "D9", "A node at rest, and so a constant, with a load of its own under way (spec §10.5)",
        "crates/lithia/src/engine/lifetime/last_item.rs",
        "        && !node.every_visible_state().any(VisibleState::holds_a_load)\n",
        "",
        "edge", "a_child_with_a_load_under_way_is_a_constant_once_it_has_landed",
    ),
    Mutation(
        "D10", "A disposed node's value kept once no child has yet to run on it (spec §10.5)",
        "crates/lithia/src/engine/lifetime/last_item.rs",
        "            None if self.node.identity().shape.ghost_fails() => self.node.release_own_value(),\n",
        "",
        "edge", "a_disposed_nodes_value_drops_with_the_last_child_to_run_on_it",
    ),
    Mutation(
        "D11", "An output under `resilience: NONE` that withstands its host-node's disposal (spec §10.5)",
        "crates/lithia/src/engine/lifetime/dispose.rs",
        "    host.outputs_inherit(host.failure_of_its_disposal().as_ref());\n",
        "    host.outputs_inherit(None);\n",
        "edge", "an_outputs_resilience_says_whether_its_hosts_disposal_fails_it",
    ),
    Mutation(
        "D12", "A keyed node that its creator may still refresh sealed as a constant (spec §10.1, Keyed nodes; "
        "§10.5)",
        "crates/lithia/src/engine/lifetime/constant.rs",
        "    node.keyed().is_some() && node.lifetime().holder()",
        "    false && node.keyed().is_some() && node.lifetime().holder()",
        "edge", "a_keyed_child_of_a_disposed_node_is_refreshed_by_its_creator",
    ),
    Mutation(
        "D13", "A child linked as its parent is disposed of taken for one made afterwards (spec §10.5)",
        "crates/lithia/src/engine/lifetime/dispose.rs",
        "    if readers.iter().any(is_new) {\n",
        "    if known.is_empty() && readers.iter().any(is_new) {\n",
        "loom", "a_second_child_made_before_the_disposal_ends_runs_on_the_last_value",
    ),
    Mutation(
        "D14", "What a body emitted before its host-node was disposed of kept from the outputs' readers (spec "
        "§10.5)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "        return deliver_after_the_run(node, batch, own_stamp.max(stabilized), polled_at, &control"
        ".scope());\n",
        "        return deliver_after_the_run(node, batch, Stamp::NONE, polled_at, &control.scope());\n",
        "edge", "what_landed_in_an_output_before_the_disposal_reaches_its_readers",
    ),
    Mutation(
        "D15", "The loads a block handed to outputs lost where its host-node is disposed of before they start "
        "(spec §10.5)",
        "crates/lithia/src/engine/lifetime/dispose.rs",
        "    load::start_without_a_run(node, node.take_unstarted_loads());\n",
        "",
        "edge", "a_host_node_disposed_of_at_once_leaves_its_outputs_their_loads",
    ),
    Mutation(
        "D16", "The last item of an output taken for its host-node's (spec §10.5)",
        "crates/lithia/src/engine/lifetime/last_item.rs",
        "self.node.id_of(self.output) == id",
        "self.node.identity().id == id",
        "edge", "the_last_change_of_an_output_reaches_every_child",
    ),
    Mutation(
        "D17", "A second disposal of a node letting go of the value the first kept for its children (spec §10.5)",
        "crates/lithia/src/engine/lifetime/last_item.rs",
        "        if !self.closed.load(Ordering::SeqCst) {\n",
        "        if false && !self.closed.load(Ordering::SeqCst) {\n",
        "edge", "a_second_disposal_does_nothing",
    ),
    Mutation(
        "D18", "A child that a parent's failure holds back letting go of the last item of another (spec §9.2, §10.5)",
        "crates/lithia/src/engine/lifetime/last_item.rs",
        "    node.visible_state().inherits_a_failure() && sched.run_state().is_some_and(owes) && propagate::may_recover(node)\n",
        "    false\n        && node.visible_state().inherits_a_failure()\n"
        "        && sched.run_state().is_some_and(owes) && propagate::may_recover(node)\n",
        "edge", "a_child_held_back_by_a_failure_runs_on_the_last_change_once_that_is_over",
    ),
    Mutation(
        "D19", "A child whose parents fail it for good keeping the last item of a disposed one (spec §10.5)",
        "crates/lithia/src/engine/lifetime/last_item.rs",
        "    node.visible_state().inherits_a_failure() && sched.run_state().is_some_and(owes) && propagate::may_recover(node)\n",
        "    node.visible_state().inherits_a_failure()\n"
        "        && sched.run_state().is_some_and(owes) && (true || propagate::may_recover(node))\n",
        "edge", "a_child_that_never_recovers_lets_go_of_the_last_item",
    ),
    Mutation(
        "D20", "The state a disposed output shows taken for a change its readers have yet to run on (spec §10.5)",
        "crates/lithia/src/engine/lifetime/last_item.rs",
        "    let is_a_change = |edge: &Edge| edge.sub_node.is_a_value() || !parent.sub_node_is_disposed(edge.sub_node);\n",
        "    let is_a_change = |_: &Edge| true;\n",
        "edge", "a_reader_of_a_disposed_outputs_state_is_not_kept_for_it",
    ),
    Mutation(
        "D21", "A keyed node of parents that change no more left open as its creator lets go of it (spec §10.1, Keyed "
        "nodes; §10.5)",
        "crates/lithia/src/engine/lifetime/support/edges.rs",
        "        if member.keyed().is_some() {\n",
        "        if false && member.keyed().is_some() {\n",
        "edge", "a_keyed_child_ends_its_streams_as_its_creator_lets_go_of_it",
    ),
    Mutation(
        "D22", "A node that the last run on a disposed node makes on that failing, not run on the last item (spec §10.5)",
        "crates/lithia/src/engine/lifetime/last_item.rs",
        "    if parents.is_empty() {\n",
        "    if true || parents.is_empty() {\n",
        "edge", "what_the_last_run_makes_runs_on_the_last_item_too",
    ),
    Mutation(
        "D23", "A node that its creator let go of reached by the last item it is kept for, so that it runs on the input "
        "that has it replaced (spec §7.2, Creator order; §10.5)",
        "crates/lithia/src/engine/lifetime/support/counts.rs",
        "    lifetime.anchors.load(Ordering::SeqCst) != 0\n",
        "    is_anchored(lifetime)\n",
        "edge", "what_the_last_run_replaces_does_not_run_on_the_last_item",
    ),
    Mutation(
        "D24", "The captures of a keyed node compared with their lock held (spec §10.1, Keyed nodes)",
        "crates/lithia/src/expand/keyed.rs",
        "        let same: bool = captured.matches(probes);\n        captured.release(",
        "        let held = node.keyed().map(|keyed: &KeyAndCapturedInputs| keyed.captured.lock());\n"
        "        let same: bool = captured.matches(probes);\n        drop(held);\n        captured.release(",
        "edge", "a_comparison_of_captures_may_wait_for_a_disposal",
    ),
    Mutation(
        "D25", "A keyed node that the last run on a disposed node refreshes failing, not run on the last item (spec §10.5)",
        "crates/lithia/src/engine/protocol/reclaim.rs",
        "    last_item::take_along(&mut node.as_node().scheduling().lock(), &disposed);\n",
        "    let _ = &disposed;\n",
        "edge", "a_keyed_child_refreshed_by_the_last_run_runs_on_the_last_item_again",
    ),
    Mutation(
        "D26", "The keyed nodes of a constant taken for ones it may still refresh (spec §10.1, Keyed nodes; §10.5)",
        "crates/lithia/src/engine/lifetime/constant.rs",
        "node.lifetime().holder().is_some_and(|creator: NodeRef| !creator.is_constant())",
        "node.lifetime().is_held()",
        "edge", "a_keyed_child_of_a_constant_is_a_constant",
    ),
    Mutation(
        "D27", "The keyed nodes of a node that becomes a constant not asked whether they are too (spec §10.5)",
        "crates/lithia/src/engine/lifetime/constant.rs",
        "    keyed.iter().for_each(last_item::come_to_rest);\n",
        "    drop(keyed);\n",
        "edge", "a_keyed_child_of_a_constant_is_a_constant",
    ),
    Mutation(
        "Q1", "No comparator by default for a value type with `PartialEq`", "crates/lithia/src/expand/options.rs",
        "        Some(Equals::plain(|old: &K, new: &K| -> bool { old == new }))\n",
        "        None\n",
        "edge", "equal_values_change_nothing_by_default",
    ),
    Mutation(
        "Q3", "The default comparator a closure, so each node allocates it and each free defers its drop",
        "crates/lithia/src/expand/options.rs",
        "        Some(Equals::plain(|old: &K, new: &K| -> bool { old == new }))\n",
        "        Some(Equals::shared(|old: &K, new: &K| -> bool { old == new }))\n",
        "lib", "the_default_comparator_is_a_plain_function",
    ),
    Mutation(
        "Q2", "`()` compared by default, so an effect's runs stop reaching its children", "crates/lithia/src/expand/options.rs",
        "        if TypeId::of::<K>() == TypeId::of::<()>() {\n",
        "        if false {\n",
        "edge", "units_no_equals_and_generic_code_propagate_every_value",
    ),
    Mutation(
        "W10", "A run ended in one section not queuing the run an entry waiting on it needs",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "    if end == RunEnd::Finished && follow_up && !sched.queued && !node.visible_state().is_ghost() {\n",
        "    if false && follow_up && !sched.queued && !node.visible_state().is_ghost() {\n",
        "edge", "a_reflow_waiting_on_a_synchronous_run_runs_once_that_run_ends",
    ),
    Mutation(
        "B2", "Added tokens joining only the list's last entry, so a step between two propagation windows spills",
        "crates/lithia/src/engine/graph/propagation_window.rs",
        "        let recent: usize = self.0.len().saturating_sub(MERGE_WINDOW);\n",
        "        let recent: usize = self.0.len().saturating_sub(1);\n",
        "lib", "appended_tokens_of_one_propagation_window_share_an_entry",
    ),
    Mutation(
        "W9", "A link under an unframed write not framing it again (Case N under the walk cut-off)",
        "crates/lithia/src/engine/protocol/link.rs",
        "        for (wave, readers) in waves {\n            reframe(&root, &readers, wave);\n        }\n",
        "        let _ = waves;\n",
        "loom", "case_n_a_join_created_under_an_unframed_write",
    ),
    Mutation(
        "W11", "`settled` not waiting for an unframed write on its way to the node (spec §7.2, Framing)",
        "crates/lithia/src/engine/graph/chain.rs",
        "    chain_root(node).is_some_and(|root: NodeRef| {\n",
        "    false && chain_root(node).is_some_and(|root: NodeRef| {\n",
        "edge", "settled_waits_for_an_unframed_write_still_above_the_node",
    ),
    Mutation(
        "W12", "A wave framed again leaving its root's list, so `settled` misses the write while the link frames it",
        "crates/lithia/src/engine/graph/scheduling/waves.rs",
        "        taken\n    }\n",
        "        unframed.waves.retain(|wave: &Wave| !wave.reframed);\n        taken\n    }\n",
        "loom", "a_node_an_unframed_write_has_yet_to_reach_is_not_quiet",
    ),
    Mutation(
        "W13", "Framing that meets an entry an uncounted release opened stopping there instead of upgrading it",
        "crates/lithia/src/engine/graph/scheduling/entries.rs",
        "        let upgrade: bool =\n"
        "            self.body_run_state().entries.get(&window.id).is_none_or(|entry: &OpenEntry| !entry.children_counted);\n",
        "        let upgrade: bool = self.body_run_state().entries.get(&window.id).is_none();\n",
        "loom", "case_n_a_join_created_under_an_unframed_write",
    ),
    Mutation(
        "W14", "A link counting a new node against a parent's uncounted entry, which no counted release meets",
        "crates/lithia/src/engine/protocol/link.rs",
        "                        .filter(|entry: &&OpenEntry| entry.children_counted)\n",
        "",
        "loom", "case_n_a_join_created_under_an_unframed_write",
    ),
    Mutation(
        "W15", "An uncounted release that carries no change not opening the entry a non-resilient child needs",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "                            || !matches!(child.identity().shape.resilience.0, Fails::Never)) =>\n",
        "                            || false) =>\n",
        "edge", "a_node_failing_through_its_parent_again_stays_failed",
    ),
    Mutation(
        "W16", "Every unframed write pruning its root's whole wave list, so a burst checks waves a quadratic number of times",
        "crates/lithia/src/engine/graph/scheduling/waves.rs",
        "        unframed.prune();\n        unframed.waves.push(wave);\n",
        "        unframed.waves.retain(|wave: &Wave| wave.under_way().is_some());\n        unframed.waves.push(wave);\n",
        "lib", "a_burst_of_unframed_writes_checks_each_wave_a_few_times",
    ),
    Mutation(
        "W17", "Settled waves left listed behind one still under way",
        "crates/lithia/src/engine/graph/scheduling/waves.rs",
        "        if self.waves.len() >= 2 * self.floor.max(4) {\n",
        "        if false && self.waves.len() >= 2 * self.floor.max(4) {\n",
        "lib", "settled_waves_behind_one_under_way_go",
    ),
    Mutation(
        "W18", "Settled waves left listed until the list doubles, so a burst's waves outlive it",
        "crates/lithia/src/engine/graph/scheduling/waves.rs",
        "        self.waves.drain(..settled);\n",
        "        let _: usize = settled;\n",
        "lib", "a_burst_of_unframed_writes_checks_each_wave_a_few_times",
    ),
    Mutation(
        "W19", "An uncounted release dropped at a child whose last run absorbed its change and has released",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "                                && (sched.body_run_state().owes_a_release()\n"
        "                                    || child.visible_state().version.load(Ordering::SeqCst) > stamp))\n",
        "                                    && sched.body_run_state().owes_a_release())\n",
        "loom", "a_change_absorbed_by_a_released_run_reaches_the_end_of_the_chain",
    ),
    Mutation(
        "W20", "A run taking an entry releasing it without the newer version a run that read its change published",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "    if entry.newest.is_some() && version > entry.newest { entry.carry.max(version) } else { entry.carry }\n",
        "    if false && version > entry.newest { entry.carry.max(version) } else { entry.carry }\n",
        "loom", "a_change_read_after_its_run_started_reaches_the_end_of_the_chain",
    ),
    Mutation(
        "W21", "A commit taking its stamp after the cell's lock is released, so a run reads the value before it",
        "crates/lithia/src/engine/graph/landing.rs",
        "    let stamp: Stamp = replace(cell, next, shared, displaced, || stamp_version(node, &changed));\n",
        "    let stamp: Stamp = { replace(cell, next, shared, displaced, || Stamp::NONE); stamp_version(node, &changed) };\n",
        "loom", "a_change_read_as_it_lands_reaches_the_end_of_the_chain",
    ),
    Mutation(
        "W22", "A node reflowed from its own body seeded like any derived node, so it reruns as a cut writer",
        "crates/lithia/src/engine/protocol/deliver.rs",
        "    node.is_derived() && writer != Some(node.identity().writer)\n",
        "    node.is_derived()\n",
        "validation", "case_w_reflow_from_its_own_body",
    ),
    Mutation(
        "W23", "A seed's entry left decidable before its children are framed, so a run another step started "
        "releases them before they wait",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "        entry.due.insert(RunReason::FRAMING);\n",
        "        let _: &mut OpenEntry = entry;\n",
        "loom", "concurrent_reflows_of_one_node_settle",
    ),
    Mutation(
        "W24", "A write's delivery carrying only a change its own stabilization made, so one another thread's "
        "stabilization made first, with nothing to release, reaches no reader of the state",
        "crates/lithia/src/engine/protocol/deliver.rs",
        "*stamp = (*stamp).max(node.stabilized_stamp());",
        "*stamp = (*stamp).max(Stamp::NONE);",
        "loom", "a_block_failing_while_written_ends_stabilized_as_it_holds",
    ),
    Mutation(
        "W25", "An async source's run entering `Pending` once it has let go of its block, so after the success "
        "of the write that stops it, and its end stabilizes `Ready` for no child",
        "crates/lithia/src/engine/graph/async_block.rs",
        "        node.block_begins();\n"
        "        if let StartedCode::Block(",
        "        drop(held);\n"
        "        node.block_begins();\n"
        "        if let StartedCode::Block(",
        "loom", "a_block_failing_while_written_ends_stabilized_as_it_holds",
    ),
    Mutation(
        "W26", "Input that waits for a run which has released holding its propagation window open, so `flush` waits for what "
        "the body awaits (spec §7.2, §11.3)",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "        Some(slot) if slot.keeps_waiting(reflow_only) && slot.has_released() => {\n",
        "        Some(slot) if false && slot.keeps_waiting(reflow_only) && slot.has_released() => {\n",
        "loom", "writes_that_wait_side_by_side_come_to_one_rerun",
    ),
    Mutation(
        "W27", "Input that came due before the run it waits for had released left open as that releases (spec §7.2)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "        if matches!(outcome, PollOutcome::Suspended { .. }) {\n            settle_input_that_waited(",
        "        if false {\n            settle_input_that_waited(",
        "loom", "input_that_waits_out_a_first_poll_settles_with_its_release",
    ),
    Mutation(
        "W28", "Input that waited for a run lost as that ends (spec §7.2)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "    if end == RunEnd::Finished && !waiting_input.is_empty() {\n        rerun_on_waiting_input(",
        "    if false {\n        rerun_on_waiting_input(",
        "loom", "input_that_waits_reruns_the_node_as_the_run_it_waits_for_ends",
    ),
    Mutation(
        "W29", "Input that waited for a protected run left waiting once a poll of it has emitted (spec §7.3 item 4)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "|input: &mut WaitingInput| !input.is_reflow_only(*ran_at))",
        "|_: &mut WaitingInput| false)",
        "loom", "input_that_waits_supersedes_the_run_as_its_poll_emits",
    ),
    Mutation(
        "W30", "A node rerun on input that waited without the writers it came with, so a cycle runs on past where it began "
        "(spec §7.4)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "            &input.writers,\n            Seed::WaitingInput",
        "            &Default::default(),\n            Seed::WaitingInput",
        "edge", "a_cycle_through_input_that_waits_ends_where_it_began",
    ),
    Mutation(
        "W31", "A superseded run handing on the propagation windows of the input that waited for it without their writers "
        "(spec §7.4)",
        "crates/lithia/src/engine/graph/scheduling/run_slot.rs",
        "            window: self.window,\n            writers: self.writers,\n",
        "            window: self.window,\n            writers: WriterSet::new(),\n",
        "lib", "a_superseded_run_hands_on_the_writers_of_the_input_that_waited_for_it",
    ),
    Mutation(
        "W32", "Input settled while it waits for a block a refresh has stopped, so `flush` returns before the next starts "
        "(spec §7.2)",
        "crates/lithia/src/engine/graph/scheduling/run_slot.rs",
        "!self.restart && !self.control.is_cancelled() && ",
        "!self.restart && ",
        "edge", "flush_waits_for_the_block_that_replaces_one_that_took_over",
    ),
    Mutation(
        "W33", "A reflow superseding the run in flight (spec §7.2)",
        "crates/lithia/src/engine/graph/scheduling/run_slot.rs",
        "        self.protected || reflow_only\n",
        "        self.protected || (false && reflow_only)\n",
        "edge", "flush_returns_while_a_reflow_waits_for_a_run",
    ),
    Mutation(
        "W34", "A child framed for the rerun of a node on input that waited, though a disposal has made that node a ghost, so "
        "the child waits for ever (spec §7.2, §10.4)",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "        Some(_) if child.runs_no_more() || parent.sub_node_is_disposed(sub_node) => None,\n",
        "        Some(_) if child.runs_no_more() => None,\n",
        "loom", "a_disposal_drops_input_that_waits",
    ),
    Mutation(
        "W35", "A reflow that waits for a run which has released holding its propagation window open (spec §7.2, §11.3)",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "        Some(slot) if slot.keeps_waiting(reflow_only) && slot.has_released() => {\n",
        "        Some(slot) if !reflow_only && slot.keeps_waiting(reflow_only) && slot.has_released() => {\n",
        "loom", "a_reflow_that_waits_meets_a_write_that_supersedes_the_run",
    ),
    Mutation(
        "W36", "A cut rerun that waited for a run coming back as a forced one, so a parent's failure that prevents it leaves "
        "the node owed a run (spec §7.2, §7.4, §9.2)",
        "crates/lithia/src/engine/graph/scheduling/entries.rs",
        "        self.due & RunReason::WHATEVER_THE_STAMPS_SAY\n",
        "        let own: RunReason = self.due & RunReason::WHATEVER_THE_STAMPS_SAY;\n"
        "        if own == RunReason::CUT_RERUN { own | RunReason::FORCE } else { own }\n",
        "lib", "input_that_waits_comes_back_for_the_reasons_it_was_due_for",
    ),
    Mutation(
        "W37", "A run that took over only propagation windows released before counted as released from its start, so `flush` "
        "returns within its first poll (spec §7.2)",
        "crates/lithia/src/engine/graph/scheduling/run_slot.rs",
        "        !self.control.first_release_done()\n            || self.served",
        "        false\n            || self.served",
        "edge", "a_successor_in_its_first_poll",
    ),
    Mutation(
        "W38", "`settled` returning while a cut writer waits for its propagation window to settle before it reruns "
        "(spec §7.4, §11.3)", "crates/lithia/src/engine/graph/scheduling/mod.rs",
        "            || self.cut_reruns_owed.any()\n", "",
        "edge", "settled_waits_for_a_cut_rerun_while_its_propagation_window_is_open",
    ),
    Mutation(
        "W39", "Input that waited for a run coming back as a forced rerun, so the node runs twice on a change that a run "
        "started meanwhile has read (spec §7.2)", "crates/lithia/src/engine/protocol/propagate.rs",
        "            entry.newest = entry.newest.max(newest);\n            entry.due.insert(due);\n",
        "            entry.newest = entry.newest.max(newest);\n            entry.due.insert(due | RunReason::FORCE);\n",
        "lib", "input_that_waits_comes_back_for_the_reasons_it_was_due_for",
    ),
    Mutation(
        "W40", "Input that waits in one scope folded without the writers of the later (spec §7.2, §7.4)",
        "crates/lithia/src/engine/graph/scheduling/run_slot.rs",
        "                kept.writers.union(&input.writers);\n", "",
        "lib", "input_that_waits_in_one_scope_folds_into_one_record",
    ),
    Mutation(
        "W41", "A superseded run handing on the propagation windows it served without the writers of the input that waited "
        "for it, which may have come in one of them (spec §7.4)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "                    record.writers.union(&input.writers);\n", "",
        "lib", "a_superseded_run_hands_on_the_writers_of_the_input_that_waited_for_it",
    ),
    Mutation(
        "P1", "A release of a derived node to a sub-node reader carrying the parent's change whatever sub-nodes it changed "
        "(spec §7.6)",
        "crates/lithia/src/engine/graph/sub_nodes.rs",
        "    if changed < carry && changed <= since && changed <= ran_at { Stamp::NONE } else { changed.min(carry) }\n",
        "    if changed < carry && changed <= since && changed <= ran_at { carry } else { carry }\n",
        "edge", "a_child_of_a_derived_node_with_sub_nodes_reruns_only_when_its_sub_node_changes",
    ),
    Mutation(
        "P2", "Racing writes into a derived node with two sub-nodes, the same: each sub-node's reader runs again for the "
        "other's change",
        "crates/lithia/src/engine/graph/sub_nodes.rs",
        "    if changed < carry && changed <= since && changed <= ran_at { Stamp::NONE } else { changed.min(carry) }\n",
        "    if changed < carry && changed <= since && changed <= ran_at { carry } else { carry }\n",
        "loom", "racing_writes_into_a_derived_node_with_sub_nodes_run_each_reader_once",
    ),
    Mutation(
        "P3", "A sub-node reader recovering from its parents' failure rerunning for a change of a sub-node it does not read",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "        list.iter().any(|parent: &NodeRef| last_item::newest_change_from(node.as_node(), parent) > ran_at)\n",
        "        list.iter().any(|parent: &NodeRef| {\n"
        "            let version: Stamp = parent.visible_state().version.load(Ordering::SeqCst);\n"
        "            version.max(parent.visible_state().stamps.stabilized_stamp()) > ran_at\n"
        "        })\n",
        "edge", "a_recovered_child_ignores_changes_to_sub_nodes_it_does_not_read",
    ),
    Mutation(
        "P4", "A derived node's release that changed no sub-node a reader reads handing it the older change it saw, so its "
        "propagation window joins the reader's run",
        "crates/lithia/src/engine/graph/sub_nodes.rs",
        "    if changed < carry && changed <= since && changed <= ran_at { Stamp::NONE } else { changed.min(carry) }\n",
        "    let _ = (since, ran_at);\n    changed.min(carry)\n",
        "edge", "a_change_of_one_sub_node_of_a_derived_node_does_not_wait_for_a_reader_of_another",
    ),
    Mutation(
        "P5", "A node never moving its state and error stamps, so no state or error reaches their readers",
        "crates/lithia/src/engine/graph/flicker.rs",
        "        if !state && !error {\n            self.stabilized_kind.store(word, Ordering::SeqCst);\n",
        "        if true {\n            self.stabilized_kind.store(word, Ordering::SeqCst);\n",
        "edge", "readers_of_the_state_and_error_stamps_run_when_either_changes",
    ),
    Mutation(
        "P6", "A reader of a node's value reading its state and error too, so a stabilized state or error reruns it",
        "crates/lithia/src/engine/graph/keyed.rs",
        "                edges.push(Edge { parent, sub_node: dep.sub_node() });\n",
        "                edges.extend([dep.sub_node(), SubNode::STATE, SubNode::ERROR].map(|sub_node: SubNode| Edge { parent, sub_node }));\n",
        "edge", "readers_of_the_state_and_error_stamps_run_when_either_changes",
    ),
    Mutation(
        "P7", "A first poll's release not raised to the state it stabilizes, so a failure reaches no reader of the "
        "state",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "                    record.carry = record.carry.max(own_stamp).max(stabilized);\n                    released += usize::from(release_or_fold(entries, node, record, since, work));\n",
        "                    record.carry = record.carry.max(own_stamp);\n                    released += usize::from(release_or_fold(entries, node, record, since, work));\n",
        "edge", "readers_of_the_state_and_error_stamps_run_when_either_changes",
    ),
    Mutation(
        "P8", "A suspended async run's pending never stabilized, so a reader of the state never sees an async cell pending",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "PollOutcome::Suspended { .. } => node.visible_state().show_pending(),",
        "PollOutcome::Suspended { .. } => {}",
        "edge", "a_reader_of_the_state_sees_an_async_cell_pending_then_ready",
    ),
    Mutation(
        "P9", "The stabilized state and error, as read without the lock, leaving the error out, so a kind stabilized "
        "with an error is found stabilized already with none (spec §7.6)",
        "crates/lithia/src/engine/graph/flicker.rs",
        "        u32::from(self.kind) | if self.error.is_some() { Stabilized::ERRORED } else { 0 }\n",
        "        u32::from(self.kind)\n",
        "lib", "a_state_stabilized_already_is_stabilized_again_only_where_an_error_may_differ",
    ),
    Mutation(
        "P10", "A run's start clearing the error, so a node rerunning after a failure is `Pending` with none (spec §3.4)",
        "crates/lithia/src/engine/graph/visible_state.rs",
        "        self.transition(phase::PENDING, phase::FAILED);\n    }\n",
        "        self.transition(phase::PENDING, phase::FAILED);\n        self.succeed(0);\n    }\n",
        "edge", "the_error_is_kept_while_a_rerun_is_pending_and_cleared_by_its_success",
    ),
    Mutation(
        "P11", "An item ending `Pending` but keeping the error, so an equal item after a failure clears none (spec §3.4)",
        "crates/lithia/src/engine/run/emit.rs",
        "            let dropped: DroppedLoads = self.with_outputs_following(node, || visible.value_is_there());\n",
        "            visible.clear_bits(phase::PENDING);\n"
        "            let dropped: DroppedLoads = DroppedLoads::default();\n",
        "edge", "an_equal_item_and_a_write_are_successes_that_clear_the_error",
    ),
    Mutation(
        "P12", "A dependency on a node's state reading its value, so its reader reruns for each change of the "
        "value (spec §7.6)",
        "crates/lithia/src/api/handle/mod.rs",
        "HandlePart::State => SubNode::state_of(self.output_index),",
        "HandlePart::State => SubNode::value_of(self.output_index),",
        "edge", "a_reader_of_the_state_reruns_only_when_it_changes_and_one_of_the_error_only_when_that_does",
    ),
    Mutation(
        "P13", "The own value's stamp of a node that is no host-node read from a slot of its own, which a change of its "
        "value never stamps (spec §7.6)",
        "crates/lithia/src/engine/graph/node.rs",
        "            (SubNode::NODE, _, None) => self.visible_state().version.load(Ordering::Acquire),\n",
        "            (SubNode::NODE, _, None) => self.visible_state().stamps.stamp(sub_node),\n",
        "lib", "the_own_value_of_a_node_without_outputs_is_stamped_by_its_version",
    ),
    Mutation(
        "P14", "What a node stabilizes stored after its stamp, so a run whose `ran_at` is past the stamp may read the "
        "state stabilized before (spec §7.6, §11.4 step 5)",
        "crates/lithia/src/engine/graph/flicker.rs",
        "        let (was, ()): (Option<Arc<Failure>>, ()) = self.stabilized_error.swap_then(now_error, || ());\n"
        "        self.stabilized_kind.store(now_word | Stabilized::BUSY, Ordering::SeqCst);\n"
        "        let stamp: Stamp = ids::next_stamp();\n"
        "        for (changed, sub_node) in [(state, SubNode::STATE), (error, SubNode::ERROR)] {\n"
        "            if changed {\n"
        "                self.set_state_or_error(sub_node, stamp);\n"
        "            }\n"
        "        }\n",
        "        let stamp: Stamp = ids::next_stamp();\n"
        "        for (changed, sub_node) in [(state, SubNode::STATE), (error, SubNode::ERROR)] {\n"
        "            if changed {\n"
        "                self.set_state_or_error(sub_node, stamp);\n"
        "            }\n"
        "        }\n"
        "        let (was, ()): (Option<Arc<Failure>>, ()) = self.stabilized_error.swap_then(now_error, || ());\n"
        "        self.stabilized_kind.store(now_word | Stabilized::BUSY, Ordering::SeqCst);\n",
        "loom", "a_reader_of_an_outputs_state_reads_its_hosts_stabilized_state",
    ),
    Mutation(
        "P15", "A reader of a node's state reading its phase, so it sees a synchronous run's passing `Pending`, which "
        "is never stabilized, and is not rerun when the run ends as it began (spec §3.4)",
        "crates/lithia/src/engine/graph/flicker.rs",
        "        Stabilized::state_of(self.stamps.last_stabilized_kind())\n",
        "        let bits: u32 = self.phase() | phase::STABILIZED_PENDING;\n"
        "        let read: u8 = self.stamps.last_stabilized_kind();\n"
        "        Stabilized::state_of(if bits & phase::GHOST != 0 { read } else { stabilized_kind(Ghost::Fail, bits).unwrap_or(read) })\n",
        "loom", "a_reader_of_an_outputs_state_reads_its_hosts_stabilized_state",
    ),
    Mutation(
        "P17", "A stabilization holding the lock not marked busy, so another's change it missed is found stabilized "
        "already without the lock and is never stabilized (spec §11.4 step 1)",
        "crates/lithia/src/engine/graph/flicker.rs",
        "        let word: u32 = self.stabilized_kind.fetch_or(Stabilized::BUSY, Ordering::SeqCst);\n",
        "        let word: u32 = self.stabilized_kind.load(Ordering::SeqCst);\n",
        "lib", "a_stabilization_under_way_is_never_found_stabilized_already_without_the_lock",
    ),
    Mutation(
        "P18", "A run its runtime's shutdown drops ended as a success, so `Ready` is stabilized for its readers "
        "and children and it never fails (spec §9.2, §11.3)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "                fail_as_the_runtime_shut_down(node);\n            }\n",
        "                work.dropped_loads.append(node.visible_state().body_ended(slot.id));\n            }\n",
        "lib", "a_run_its_runtime_drops_is_stabilized_failed_and_never_ready_first",
    ),
    Mutation(
        "P19", "A stabilization waking the streams of the state and error under the scheduling lock its caller may hold "
        "(spec §11.4 step 1)",
        "crates/lithia/src/engine/graph/flicker.rs",
        "        drop(stabilized);\n        drop(was);\n        stamp\n",
        "        drop(stabilized);\n        drop(was);\n        self.wake();\n        stamp\n",
        "lib", "a_stabilization_wakes_state_and_error_streams_with_no_scheduling_lock_held",
    ),
    Mutation(
        "P20", "A node its parents keep failing failed anew, and logged, at each propagation window, though its causes are "
        "the same (spec §9.2)",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "    if node.visible_state().inherited_failure().as_ref().is_some_and(same) {\n",
        "    if node.visible_state().inherited_failure().as_ref().is_some_and(same) && false {\n",
        "lib", "a_failure_through_the_parents_is_kept_while_its_causes_stay_the_same",
    ),
    Mutation(
        "P21", "A disposed parent contributing a new failure at each propagation window, so a node it keeps failing is failed anew "
        "(spec §9.2)",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "    kept.unwrap_or_else(|| Arc::new(Failure::new(DISPOSED, *site)))\n",
        "    kept.filter(|_: &Arc<Failure>| false).unwrap_or_else(|| Arc::new(Failure::new(DISPOSED, *site)))\n",
        "edge", "a_node_failed_by_a_disposed_parent_keeps_its_failure",
    ),
    Mutation(
        "P22", "An output's state never stabilized, so its readers see it `Pending` past its first emit (spec "
        "§3.7 rule 5, §7.6)",
        "crates/lithia/src/engine/graph/fed_by_body.rs",
        "            newest.max(cell.visible_state().stabilize(cell.disposed().0))\n",
        "            let _ = cell;\n"
        "            newest\n",
        "edge", "an_outputs_state_changes_at_its_first_emit_though_its_host_node_stays_ready",
    ),
    Mutation(
        "P23", "A write that ends a wait released to the readers of the value alone, so a reader of the state "
        "of a node without a block never sees it end (spec §3.7 rule 5, §7.6)",
        "crates/lithia/src/engine/run/emit.rs",
        "            EndedOrBegun::Wait => changed.with(SubNode::state_of(output)),\n",
        "            EndedOrBegun::Wait => changed,\n",
        "edge", "a_reader_of_a_plain_nodes_state_reruns_as_its_load_starts_and_as_it_lands",
    ),
    Mutation(
        "P24", "A `Pending` an item cleared still stabilized, so a later synchronous run's passing `Pending` is "
        "stabilized (spec §7.6)",
        "crates/lithia/src/engine/graph/visible_state.rs",
        "        let bits: u32 = if bits & phase::PENDING != 0 { bits | phase::STABILIZED_PENDING } else { bits };\n",
        "",
        "lib", "what_a_node_stabilizes_follows_its_phase_alone",
    ),
    Mutation(
        "P25", "P17 against the loom model: a stabilization under way not marked busy (spec §11.4 step 1)",
        "crates/lithia/src/engine/graph/flicker.rs",
        "        let word: u32 = self.stabilized_kind.fetch_or(Stabilized::BUSY, Ordering::SeqCst);\n",
        "        let word: u32 = self.stabilized_kind.load(Ordering::SeqCst);\n",
        "loom", "a_stabilization_racing_a_success_ends_stabilized_as_the_node_holds",
    ),
    Mutation(
        "P26", "A stabilization reading the state and error before it takes the stabilization lock, so it records an "
        "error another stabilization replaced meanwhile (spec §11.4 step 1)",
        "crates/lithia/src/engine/graph/flicker.rs",
        "        self.stamps\n"
        "            .stabilize(|| stabilized_kind(ghost, self.phase()).map(|kind: u8| Stabilized { kind, error: self.error() }))\n",
        "        let now: Option<Stabilized> =\n"
        "            stabilized_kind(ghost, self.phase()).map(|kind: u8| Stabilized { kind, error: self.error() });\n"
        "        self.stamps.stabilize(|| now)\n",
        "loom", "two_failures_stabilized_at_once_end_stabilized_on_the_error_held",
    ),
    Mutation(
        "P27", "A stabilization clearing its busy mark before it takes its stamp, so a stabilization finding the state "
        "stabilized already carries a stabilized stamp not yet set (spec §7.6)",
        "crates/lithia/src/engine/graph/flicker.rs",
        "        self.stabilized_kind.store(now_word | Stabilized::BUSY, Ordering::SeqCst);\n",
        "        self.stabilized_kind.store(now_word, Ordering::SeqCst);\n",
        "loom", "a_stabilization_that_finds_the_state_stabilized_already_sees_its_stamp",
    ),
    Mutation(
        "N1", "A value in parentheses passed on with them, so `unused_parens` fires in the caller's code",
        "crates/parsing/src/syntax/mod.rs",
        "        Expr::Paren(paren) => &paren.expr,\n        _ => expr,\n",
        "        _ => expr,\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "N2", "A dependency used only through field paths captured whole, as if the body wrote every field",
        "crates/macro/src/node/emitted_pieces.rs",
        "    if let (CaptureClass::Paths { all, written }, false) = (class, moved) {\n",
        "    if let (CaptureClass::Paths { all, written }, false, false) = (class, moved, dependency) {\n",
        "edge", "a_dependency_on_a_field_path_writes_only_the_fields_the_body_writes",
    ),
    Mutation(
        "N3", "A read dereferenced wherever it stands, so a `let` that keeps the `Ref` fails to compile",
        "crates/macro/src/node/reads.rs",
        "    fn visit_expr_mut(&mut self, expr: &mut Expr) {\n        match expr {\n",
        "    fn visit_expr_mut(&mut self, expr: &mut Expr) {\n        if self.read(expr).is_some() {\n"
        "            return self.operand(expr);\n        }\n        match expr {\n",
        "macro", "reads_are_dereferenced_where_a_ref_cannot_stand",
    ),
    Mutation(
        "N4", "A closure parameter named like a dependency not shadowing it, so the closure's own `count.get() + 1` "
        "is dereferenced",
        "crates/macro/src/node/reads.rs",
        "                for input in &closure.inputs {\n                    self.bind(input);\n                }\n",
        "",
        "compile", "compile_errors",
    ),
    Mutation(
        "N5", "A range of two reads dereferenced at both ends, so a range of `Ref`s fails to compile",
        "crates/macro/src/node/reads.rs",
        "                let beside: bool = matches!(ends, [Some(true), Some(false)] | [Some(false), Some(true)]);\n",
        "                let beside: bool = matches!(ends, [Some(true), Some(_)] | [Some(_), Some(true)]);\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "N6", "A field's value read as a plain expression, so a bare `|pair.x| …` field fails to parse",
        "crates/parsing/src/hosted.rs",
        "    let value: Expr = if closure_ahead(input) {\n",
        "    let value: Expr = if false {\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "N7", "An emit's name compared with `r#` kept, so `emit { high: … }` cannot write the output `r#high`",
        "crates/macro/src/node/hosted.rs",
        "output.name.unraw() == name.unraw()",
        "output.name == *name",
        "macro", "forms_with_outputs_parse_and_expand",
    ),
    Mutation(
        "N8", "Two places taken as alternatives whenever neither's `cfg`s hold the other's, so `cfg(unix)` and "
        "`cfg(test)` may share a name", "crates/parsing/src/site/naming.rs",
        "!a.iter().any(|x: &String| b.iter().any(|y: &String| negates(x, y) || negates(y, x)))",
        "a.iter().all(|cfg: &String| b.contains(cfg)) || b.iter().all(|cfg: &String| a.contains(cfg))",
        "parsing", "only_a_predicate_and_its_negation_keep_two_places_apart",
    ),
    Mutation(
        "N9", "Ordinals counted across `cfg` alternatives, so a name differs per platform",
        "crates/parsing/src/site/naming.rs",
        ".filter(|(other, _): &&Numbered| built_together(other, &cfgs))",
        ".filter(|_: &&Numbered| true)",
        "parsing", "only_a_predicate_and_its_negation_keep_two_places_apart",
    ),
    Mutation(
        "N10", "Unnamed sites compared by their PascalCase names, which collide where Rust's items do not",
        "crates/parsing/src/site/naming.rs",
        "let paths: Vec<String> = sites.iter().map(|site: &&Site| site.path()).collect();",
        "let paths: Vec<String> = sites.iter().map(|site: &&Site| site.name()).collect();",
        "parsing", "unnamed_sites_collide_by_node_path_and_named_ones_by_name",
    ),
    Mutation(
        "N11", "A file's recent time trusted, so an edit of the same length within the clock's resolution goes unseen",
        "crates/parsing/src/site/cache.rs",
        "        .is_none_or(|modified: SystemTime| modified.checked_add(RACY).is_none_or(|end: SystemTime| end > checked));\n",
        "        .is_none_or(|_: SystemTime| false);\n",
        "parsing", "the_cache_reads_a_file_again_only_where_its_length_or_time_changes_or_its_time_is_recent",
    ),
    Mutation(
        "N12", "A `types!()` inside an item taken for its module's", "crates/parsing/src/site/mod.rs",
        "        if call.depth > 0 {\n            return Ok(Placement::InItem);\n        }\n",
        "",
        "parsing", "a_types_call_stands_once_among_its_modules_items",
    ),
    Mutation(
        "N13", "rustc's printing compared as it is, so a doc comment in a named site refuses the site",
        "crates/parsing/src/site/naming.rs",
        "let relexed: String = super::walk::relexed(tokens).unwrap_or_else(|| tokens.to_owned());",
        "let relexed: String = tokens.to_owned();",
        "parsing", "a_call_is_taken_as_written_however_its_tokens_print",
    ),
    Mutation(
        "N14", "A generic parameter of the site's function left to rustc's \"cannot find type\" at `types!()`",
        "crates/macro/src/types/refusals.rs",
        "if seen.contains(&local.as_str()) || !mentions.0.contains(local) {",
        "if seen.contains(&local.as_str()) || true {",
        "macro", "a_types_items_bring_into_scope_are_refused_with_their_items",
    ),
    Mutation(
        "N15", "A named sub-graph's body of another value than `()` left to rustc's mismatch at the whole `node!`",
        "crates/macro/src/node/derived.rs",
        "    if target.unit_host()\n        && let Expr::Block(block) = &mut body\n",
        "    if false\n        && let Expr::Block(block) = &mut body\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "N16", "An unnamed sub-graph's `SubGraphType` constants not its struct's",
        "crates/lithia/src/api/sub_graph/mod.rs",
        "    const PATH: &'static str = F::PATH;\n",
        "    const PATH: &'static str = F::NAME;\n",
        "named", "code_generic_over_generated_takes_a_named_sub_graph_and_an_unnamed_one_alike",
    ),
    Mutation(
        "N17", "A field's sub-graph in an unnamed one not given its outer's node path", "crates/macro/src/node/fields.rs",
        "let field_path: String = format!(\"{path}.{field_name}\");",
        "let field_path: String = format!(\"@{field_name}\");",
        "macro", "a_fields_sub_graph_takes_its_outers_name_and_node_path",
    ),
    Mutation(
        "N18", "The first binding of a name before its use taken, so a `let` does not shadow the one before it",
        "crates/parsing/src/site/bindings.rs",
        "seen.checked_sub(1).map(|latest: usize| &self.bindings[bound[latest]])",
        "(seen > 0).then(|| &self.bindings[bound[0]])",
        "parsing", "a_name_resolves_to_the_latest_binding_before_it_in_its_scopes",
    ),
    Mutation(
        "N19", "A `let` seen from its start, so `let d = d.clone();` reads itself",
        "crates/parsing/src/site/walk.rs",
        "        let from: Position = end(local.semi_token.spans[0]);\n",
        "        let from: Position = position(local.let_token.span);\n",
        "parsing", "a_name_resolves_to_the_latest_binding_before_it_in_its_scopes",
    ),
    Mutation(
        "N20", "A name looked for past its item, so a nested function sees the locals around it",
        "crates/parsing/src/site/bindings.rs",
        "            if self.scopes[index].region == Region::Item {\n                break;\n            }\n",
        "",
        "parsing", "a_name_resolves_to_the_latest_binding_before_it_in_its_scopes",
    ),
    Mutation(
        "N21", "A name used inside another macro's call resolved, though the macro may bind it",
        "crates/parsing/src/site/bindings.rs",
        "        if let Some(call) = inside {\n            return Resolution::InMacro(call.clone());\n        }\n",
        "",
        "parsing", "a_pattern_binds_names_that_say_nothing_where_it_binds_them",
    ),
    Mutation(
        "N22", "A `node!` closure's parameters bound as a closure's, so a dependency hides the node it names",
        "crates/parsing/src/site/walk.rs",
        "            if !transparent {\n",
        "            if transparent || true {\n",
        "parsing", "a_node_call_binds_its_fields_and_renames_and_its_dependencies_are_the_names_around_it",
    ),
    Mutation(
        "N23", "A named site's fields never followed to their bindings, so an existing derived node is taken for a source",
        "crates/parsing/src/site/infer.rs",
        "            _ => reader.fields(&input, &mut Vec::new(), &mut found),\n",
        "            _ => {}\n",
        "parsing", "a_fields_handle_and_type_follow_its_value_to_its_binding",
    ),
    Mutation(
        "N24", "An unsuffixed number taken for an `i32`, though rustc may infer another type",
        "crates/parsing/src/site/bindings.rs",
        "        Lit::Int(int) if !int.suffix().is_empty() => Some(int.suffix().to_owned()),\n",
        "        Lit::Int(int) => Some(if int.suffix().is_empty() { \"i32\" } else { int.suffix() }.to_owned()),\n",
        "parsing", "a_field_its_file_says_too_little_of_names_why_and_the_fix",
    ),
    Mutation(
        "N25", "`DerivedHandle<T>` written at a field taken for its value's type", "crates/parsing/src/layout.rs",
        "        \"DerivedHandle\" => Role::Derived,\n",
        "        \"DerivedHandle\" => return None,\n",
        "parsing", "a_field_its_file_says_too_little_of_names_why_and_the_fix",
    ),
    Mutation(
        "N26", "A nested sub-graph's fields not checked at the site, whose nested `node!` no longer checks them",
        "crates/macro/src/node/target.rs",
        "        if let Some(inner) = &sub.nested {\n            untyped(inner, errors);\n            continue;\n        }\n",
        "        if sub.nested.is_some() {\n            continue;\n        }\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "N27", "Following a binding past `DEPTH`", "crates/parsing/src/site/mod.rs",
        "        while hops.len() < MAX_FOLLOW_DEPTH {\n",
        "        while hops.len() <= MAX_FOLLOW_DEPTH {\n",
        "parsing", "following_goes_through_clones_borrows_moves_and_accessors_to_a_depth",
    ),
    Mutation(
        "N28", "A named site's field given a reference to a handle keeps the reference, which its type cannot hold",
        "crates/macro/src/node/fields.rs",
        "SubGraphTarget::Named { .. } => quote_spanned!(at=> #lithia::__private::owned(#checked)),",
        "SubGraphTarget::Named { .. } => checked,",
        "compile", "compile_errors",
    ),
    Mutation(
        "N29", "A cast read as no type, so `start as u32` at a field or a named leaf says nothing",
        "crates/parsing/src/site/bindings.rs",
        "        Expr::Cast(cast) => BindingInit::Cast(super::walk::type_text(&cast.ty)),\n",
        "        Expr::Cast(_) => BindingInit::Unread,\n",
        "parsing", "a_cast_and_a_typed_init_say_their_types_and_a_named_leaf_is_its_handle",
    ),
    Mutation(
        "N30", "A leaf its `let` names taking no name, so an item or import of its name is hidden, not reported",
        "crates/parsing/src/site/mod.rs",
        "                && (site.sub_graph || site.named.is_some())\n",
        "                && site.sub_graph\n",
        "parsing", "collisions_name_both_places",
    ),
    Mutation(
        "N31", "A named leaf's `node!` not checking its file, so a value of no type said is rustc's mismatch elsewhere",
        "crates/macro/src/node/target.rs",
        "    let Some(named) = &naming.named else { return Ok(naming) };\n",
        "    let Some(named) = naming.named.as_ref().filter(|_| false) else { return Ok(naming) };\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "N32", "A named type's private field private to the types' module, which the module it was written in cannot reach",
        "crates/macro/src/types/define.rs",
        "        Visibility::Inherited => syn::parse_quote!(self),\n",
        "        Visibility::Inherited => return TokenStream::new(),\n",
        # The validation crate's own `hidden` reads such a field, so none of its suites builds under this mutation.
        "macro", "types_and_visibilities_are_spelled_for_the_types_module_inside_the_site_module",
    ),
    Mutation(
        "N33", "A `super::` path at a named site read from the types' module, where it names the wrong module",
        "crates/macro/src/types/define.rs",
        "            } else if first.ident == \"super\" {\n",
        "            } else if false {\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "N34", "Each named `node!` finds its module's collisions again, so naming a module's sites costs the square "
        "of their number", "crates/parsing/src/site/mod.rs",
        "        let collision: Collision = self\n            .module_collisions(&site.module)\n            .iter()\n",
        "        let owned: Vec<Site> = self.typed(&site.module).into_iter().cloned().collect();\n"
        "        let refs: Vec<&Site> = owned.iter().collect();\n"
        "        let collision: Collision = naming::collisions(&refs, &self.declared_in(&site.module))\n            .iter()\n",
        "cost", "naming_a_modules_sites_costs_in_proportion_to_their_number",
    ),
    Mutation(
        "N35", "A branch of a named `let` counted as another binding of its name, so it takes another node path",
        "crates/parsing/src/site/naming.rs",
        "        let ordinal: usize = match shared.and_then(|head: Position| ordinals.get(&head)) {\n",
        "        let ordinal: usize = match None::<&usize> {\n",
        "parsing", "one_named_let_over_several_calls_names_them_alike",
    ),
    Mutation(
        "N36", "The `node!`s of one named `let` compared without their fields' types",
        "crates/parsing/src/site/alike.rs",
        "        if ty_a != ty_b {\n",
        "        if false {\n",
        "parsing", "the_calls_of_one_named_let_that_differ_name_both_and_the_first_difference",
    ),
    Mutation(
        "N37", "A `use` in a function's body not counted among the names its site cannot name",
        "crates/parsing/src/site/walk.rs",
        "        if let Item::Use(import) = item {\n",
        "        if let (false, Item::Use(import)) = (true, item) {\n",
        "parsing", "a_use_in_a_functions_body_is_a_name_its_site_cannot_name",
    ),
    Mutation(
        "N38", "An earlier field written `inner: node!(…)` not read as one that holds a sub-graph",
        "crates/parsing/src/site/infer.rs",
        "        BindingInit::Node(BoundNodeForm::Value { value, kept: false }) => holds_graph(value),\n",
        "        BindingInit::Node(BoundNodeForm::Value { value: _, kept: false }) => false,\n",
        "parsing", "every_reason_a_field_says_too_little_names_the_value_and_the_fix",
    ),
    Mutation(
        "N39", "A named `let` in a `macro_rules!` body not reported, so its call falls back unnamed",
        "crates/parsing/src/site/naming.rs",
        "match (sites.locate(at.line, at.column), sites.in_macro(line, column)) {",
        "match (sites.locate(at.line, at.column), None::<(String, String)>) {",
        "parsing", "a_named_let_in_a_macro_rules_body_names_no_site_and_says_where_it_stands",
    ),
    Mutation(
        "N40", "A module's `include!`d files not followed, so `types!()` defines none of their named types",
        "crates/parsing/src/site/include.rs",
        "        follow(&path, &inner, &[], seen, found);\n        found.push((path, inner));\n",
        "        let _: (PathBuf, std::sync::Arc<FileSites>) = (path, inner);\n",
        "parsing", "a_modules_included_files_are_followed_and_name_their_includer",
    ),
    Mutation(
        "N41", "A named site of an included file not finding the file that includes it, nor its `types!()`",
        "crates/parsing/src/site/include.rs",
        "            if include.target.resolve(&candidate).is_some_and(|path: PathBuf| canonical(&path) == wanted) {\n",
        "            if false {\n",
        "parsing", "a_modules_included_files_are_followed_and_name_their_includer",
    ),
    Mutation(
        "N42", "A standalone doctest's hidden lines read with their `# `, so its code does not parse",
        "crates/parsing/src/site/doctest.rs",
        "                hidden(&text[cut..])\n",
        "                text[cut..].to_owned()\n",
        "parsing", "a_standalone_doctests_calls_are_found_in_the_doc_comment_its_code_comes_from",
    ),
    Mutation(
        "N43", "A standalone doctest's calls looked for at rustdoc's positions in the file, where none stands",
        "crates/parsing/src/site/doctest.rs",
        "        Some(offset) => in_doctest(file, offset, line, column, call),\n",
        "        Some(_) => file_sites(file).map(|sites: Arc<FileSites>| (sites, at)),\n",
        "doc", "",
    ),
    Mutation(
        "N44", "`Display` generated for a host-node of `()`, which a user's own `Display` then conflicts with",
        "crates/macro/src/types/impls.rs",
        "        if !matches!(value, Type::Tuple(unit) if unit.elems.is_empty()) {\n",
        "        if true {\n",
        "macro", "only_a_view_whose_host_node_reads_a_value_of_another_type_than_unit_is_display",
    ),
    Mutation(
        "N45", "A named type's path through the file's inline modules not followed, so the field takes it for a value",
        "crates/parsing/src/site/infer.rs",
        "        if !self.sites.has_module(&module) {\n",
        "        if true {\n",
        "parsing", "a_named_type_of_an_inline_module_is_held_by_its_path",
    ),
    Mutation(
        "N46", "Following past eight bindings names the last binding followed, not the field's value",
        "crates/parsing/src/site/infer.rs",
        "            let origin: &str = if origin.is_empty() { name } else { &origin };\n",
        "            let origin: &str = if origin.is_empty() { name } else { name };\n",
        "parsing", "every_reason_a_field_says_too_little_names_the_value_and_the_fix",
    ),
    Mutation(
        "N47", "A `node!` of a value of a written type that is no handle read as saying nothing",
        "crates/parsing/src/site/infer.rs",
        "                InferenceResult::Typed(ty, _) if explicit => InferenceResult::Node(InferredHandle::Source, Ok(ty)),\n",
        "                InferenceResult::Typed(ty, _) if explicit && false => InferenceResult::Node(InferredHandle::Source, Ok(ty)),\n",
        "parsing", "every_reason_a_field_says_too_little_names_the_value_and_the_fix",
    ),
    Mutation(
        "N48", "The values' view holding a derived sub-node as its node, as the read-only view does, not as its value",
        "crates/macro/src/types/define.rs",
        "        (ViewKind::Dto, _) => value.clone(),\n",
        "        (ViewKind::Dto, Role::Derived) => quote!(::lithia::DerivedHandle<#value>),\n        (ViewKind::Dto, _) => value.clone(),\n",
        "macro", "every_view_holds_each_sub_node_as_its_role_takes_it_there",
    ),
    Mutation(
        "N49", "An unnamed leaf named by its position, not its site, so its name and node path move with the lines above it",
        "crates/parsing/src/site/naming.rs",
        "            Some((sites, site)) if !site.sub_graph && site.written_as(tokens) => ",
        "            Some((sites, site)) if !site.sub_graph && site.named.is_some() && site.written_as(tokens) => ",
        "parsing", "a_leaf_is_named_by_its_site_and_typed_only_where_its_let_names_it",
    ),
    Mutation(
        "N50", "A field's own node given no name by its outer `node!`, so its site falls back to its position",
        "crates/macro/src/node/fields.rs",
        "                with_option(form, quote!(__lithia_name: (#joined, #field_path) #holds #value #output #key))\n",
        "                with_option(form, quote!(__lithia_site: () #holds #value #output #key))\n",
        "macro", "a_fields_sub_graph_takes_its_outers_name_and_node_path",
    ),
    Mutation(
        "N51", "A named type's `Display` bound where it is written, so one whose host-node's value is not `Display` fails "
        "to compile",
        "crates/lithia/src/expand/views.rs",
        "            for<'__lithia> $handle: ::core::fmt::Display,\n",
        "            $handle: ::core::fmt::Display,\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "N52", "A nested sub-graph held as its own type in every view, not as that view's",
        "crates/macro/src/types/define.rs",
        "                let ident: Ident = suffixed(hidden, view.suffix());\n",
        "                let ident: Ident = hidden.clone();\n",
        "macro", "every_view_holds_each_sub_node_as_its_role_takes_it_there",
    ),
    Mutation(
        "N53", "Another site's named type held as its own type in every view, and its trait named as the type",
        "crates/macro/src/types/define.rs",
        "        last.ident = suffixed(&last.ident, suffix);\n",
        "        last.ident = suffixed(&last.ident, \"\");\n",
        "macro", "a_field_of_another_modules_named_type_is_held_by_its_path_in_each_view",
    ),
    Mutation(
        "N54", "The attributes `types!(…)` is given put on the outer type only, not on the types nested in it",
        "crates/macro/src/types/define.rs",
        "                let inner_module: TokenStream = define(inner, &inner_tree, &inner_path, context, items, impls);\n",
        "                let bare: super::Context<'_> =\n"
        "                    super::Context { attributes: &crate::carried::CarriedAttributes::default(), ..*context };\n"
        "                let inner_module: TokenStream = define(inner, &inner_tree, &inner_path, &bare, items, impls);\n",
        "macro", "attributes_go_on_the_views_they_name_and_the_ecosystems_on_its_view_and_no_alias",
    ),
    Mutation(
        "N55", "A derive of `Debug` for every view kept on the views of handles, which conflicts with their own",
        "crates/macro/src/carried.rs",
        "            } else if !standard(path, \"clone\", \"Clone\") && !standard(path, \"fmt\", \"Debug\") {\n",
        "            } else if !standard(path, \"clone\", \"Clone\") {\n",
        "macro", "unlabelled_attributes_go_on_every_view_and_the_handles_leave_out_the_derives_they_have",
    ),
    Mutation(
        "N56", "An unnamed sub-graph's struct carrying the ecosystem's attributes of one view, as linbo's schema of the values",
        "crates/macro/src/carried.rs",
        "        .filter(|attribute: &&lithia_ecosystem::Attribute| attribute.view().is_none())\n",
        "",
        "macro", "the_ecosystems_attributes_go_on_the_view_each_names",
    ),
    Mutation(
        "N57", "A label's attributes put on every view, as unlabelled ones are",
        "crates/macro/src/carried.rs",
        "                Some(view) => kept.add(Some(view), &attribute(carried(meta, Handles::Labelled, &mut refused))),\n",
        "                Some(_) => kept.add(None, &attribute(carried(meta, Handles::Labelled, &mut refused))),\n",
        "macro", "a_label_puts_its_attributes_on_its_view_alone_in_the_order_given",
    ),
    Mutation(
        "N58", "The values' view refusing a derive of `Default` and leaving out `Clone` and `Debug`, as a view of handles does",
        "crates/macro/src/carried.rs",
        "                    kept.add(Some(ViewKind::Dto), &attribute(carried(meta, Handles::None, &mut refused)))\n",
        "                    kept.add(Some(ViewKind::Dto), &attribute(carried(meta, Handles::Labelled, &mut refused)))\n",
        "macro", "a_label_puts_its_attributes_on_its_view_alone_in_the_order_given",
    ),
    Mutation(
        "N59", "A named type's trait reading its private sub-nodes too, for whoever names the trait",
        "crates/macro/src/types/define.rs",
        "            if !matches!(sub.vis, Visibility::Public(_)) {\n                return None;\n            }\n"
        "            let (assoc, label, getter)",
        "            let (assoc, label, getter)",
        "macro", "each_view_links_to_the_others_and_has_the_types_trait_of_its_pub_sub_nodes",
    ),
    Mutation(
        "N60", "A named site's views taking no name in its module, so an item of a view's name hides it unreported",
        "crates/parsing/src/names.rs",
        "    let mut names: Vec<String> = VIEWS.into_iter().map(|view: ViewKind| view_name(ty, view)).collect();\n",
        "    let mut names: Vec<String> = vec![ty.to_owned()];\n",
        "parsing", "a_named_sites_views_and_trait_take_their_names_too",
    ),
    Mutation(
        "N62", "Two nested fields whose types coincide reported again for each of their views and traits",
        "crates/macro/src/types/refusals.rs",
        "            earlier == nested && !(of.is_some() && of == other)\n",
        "            earlier == nested && of.is_some() == other.is_some()\n",
        "macro", "nested_types_without_a_name_of_their_own_are_refused",
    ),
    Mutation(
        "N63", "The values' view keeping a sub-node that is `pub(crate)`, `pub(super)` or `pub(in …)`, which is never "
        "networked",
        "crates/macro/src/types/define.rs",
        "view != ViewKind::Dto || matches!(field.sub.vis, Visibility::Public(_)) };\n",
        "view != ViewKind::Dto || !matches!(field.sub.vis, Visibility::Inherited) };\n",
        "macro", "the_values_view_holds_only_pub_sub_nodes_and_no_host_nodes_value",
    ),
    Mutation(
        "N64", "The values' view holding its host-node's value, which has no visibility of its own",
        "crates/macro/src/types/define.rs",
        "                #vis struct #view_ident {\n                    #(#view_fields)*\n",
        "                #vis struct #view_ident {\n                    pub node: #lithia::NodeOf<#view_ident>,\n"
        "                    #(#view_fields)*\n",
        "macro", "the_values_view_holds_only_pub_sub_nodes_and_no_host_nodes_value",
    ),
    Mutation(
        "N65", "The values' view naming among its subtles the sub-nodes that are not `pub`, which it does not hold",
        "crates/macro/src/types/impls.rs",
        "        .filter(|field: &&Field<'_>| view != ViewKind::Dto || matches!(field.sub.vis, Visibility::Public(_)))\n",
        "        .filter(|_: &&Field<'_>| true)\n",
        "named", "a_named_type_tells_its_name_node_path_and_sub_nodes",
    ),
    Mutation(
        "N66", "A function's `return`s not read, so only its body's tail is named by its return type",
        "crates/parsing/src/site/walk.rs",
        "            positions.extend(returns.0);\n",
        "            drop(returns.0);\n",
        "parsing", "a_functions_value_is_named_by_its_return_type",
    ),
    Mutation(
        "N67", "A field written as a `node!` built by that call, so a fallback names it as an unbound call",
        "crates/macro/src/node/fields.rs",
        "field_call(&field.form).map_or_else(",
        "field_call(&field.form).filter(|_: &syn::Macro| false).map_or_else(",
        "macro", "a_field_written_as_a_node_call_is_named_by_its_field",
    ),
    Mutation(
        "N68", "A field's `node!` named as a call of the file no `let` binds, taking an ordinal of its item",
        "crates/parsing/src/site/walk.rs",
        "            if let Some(call) = naming::field_call(&field.form) {\n",
        "            if let Some(call) = naming::field_call(&field.form).filter(|_: &syn::Macro| false) {\n",
        "parsing", "a_fields_node_call_is_named_by_its_outer_and_its_field",
    ),
    Mutation(
        "N69", "A type alias of the module taken for any item, so a site its name collides with is not told to write "
        "the handle in its place", "crates/parsing/src/site/walk.rs",
        "Declaration::Alias(type_text(&item.ty))",
        "kind(\"type alias\")",
        "parsing", "a_name_its_module_declares_or_imports_says_what_it_is_and_how_to_mend_it",
    ),
    Mutation(
        "N70", "A trait's impl written in a node path by its self type alone, so two impls of one type share a path",
        "crates/parsing/src/site/walk.rs",
        "Some((name, _)) => format!(\"<{ty} as {}>\", spell(name.to_token_stream())),",
        "Some(_) => format!(\"<{ty}>\"),",
        "parsing", "impls_spell_their_generic_arguments",
    ),
    Mutation(
        "N71", "The ecosystem's hook showing a derived subtle as a source, so a crate built on lithia would try to set it",
        "crates/macro/src/types/impls.rs",
        "Role::Derived => quote!(Derived),",
        "Role::Derived => quote!(Source),",
        "named", "a_crate_built_on_lithia_reads_writes_and_subscribes_through_the_hidden_hook",
    ),
    Mutation(
        "N72", "An unlabelled derive no handle can have put on the views of handles, left to rustc's error at each",
        "crates/macro/src/carried.rs",
        "if handles == Handles::Unlabelled && never_handles(path) {",
        "if handles == Handles::Unlabelled && never_handles(path) && path.segments.is_empty() {",
        "macro", "an_unlabelled_derive_no_handle_can_have_is_refused_and_put_on_the_values",
    ),
    Mutation(
        "N73", "A raw `r#node` compared as written, so a field or an output of that name hides every handle's `node`",
        "crates/parsing/src/hosted.rs",
        '    (name.unraw() == "node").then(|| syn::Error::new_spanned(name, diagnostics::reserved_name(what)))\n',
        '    (*name == "node").then(|| syn::Error::new_spanned(name, diagnostics::reserved_name(what)))\n',
        "forms", "a_field_or_an_output_named_node_is_refused_in_every_form_that_declares_one",
    ),
    Mutation(
        "N74", "A host-node's one output named `node`, written without parentheses, let through",
        "crates/parsing/src/hosted.rs",
        "    if let Some(error) = refuse_reserved(&name, \"output\") {\n        return Err(error);\n    }\n"
        "    let mut output: OutputSpec = OutputSpec::named(vis, name, ty);\n",
        "    let mut output: OutputSpec = OutputSpec::named(vis, name, ty);\n",
        "forms", "a_field_or_an_output_named_node_is_refused_in_every_form_that_declares_one",
    ),
    Mutation(
        "N75", "A named type's field refused for a sub-node named `node` taken for a source node, whose type it then asks",
        "crates/parsing/src/layout.rs",
        "        Err(error) if names_node(&error) => return Role::Graph(form.clone()),\n",
        "        Err(error) if names_node(&error) => return Role::Source,\n",
        "forms", "a_named_types_field_refused_for_a_sub_node_named_node_is_a_sub_graph_still",
    ),
    Mutation(
        "N76", "A sub-graph's `node.scoped()` marking nothing, so its host-node outlives its last handle",
        "crates/lithia/src/api/handle/node_of.rs",
        "        self.inner.__lithia_scope();\n",
        "        let _ = &self.inner;\n",
        "edge", "a_node_scopes_in_place_and_a_plain_handle_keeps_its_own_methods_beside_its_nodes",
    ),
    Mutation(
        "N77", "A node's `modify` publishing its value unchanged, the copy it handed `f` dropped",
        "crates/lithia/src/api/handle/node_of.rs",
        "    f(&mut copy);\n",
        "    f(&mut copy.clone());\n",
        "edge", "a_sub_graphs_node_has_everything_about_its_host_node",
    ),
    Mutation(
        "N78", "A named type's set-only view given its own `set` beside its `node`, so a getter `set` of its trait is hidden",
        "crates/macro/src/types/impls.rs",
        "    let subtles: TokenStream = subtles_of(fields, &this, cfgs);\n    quote! {\n",
        "    let subtles: TokenStream = subtles_of(fields, &this, cfgs);\n"
        "    let set: TokenStream = match view == ViewKind::Setter && host.writes() {\n"
        "        true => quote!(impl #this { pub fn set(&self, value: #value) {\n"
        "            #lithia::Writable::set(#lithia::NodeOf::__lithia_inner(&self.node), value);\n"
        "        } }),\n"
        "        false => TokenStream::new(),\n"
        "    };\n"
        "    quote! {\n        #set\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "N79", "A sub-graph's own `get` beside its `node`'s, so its namespace is no longer its sub-nodes' alone",
        "crates/lithia/src/api/sub_graph/mod.rs",
        "    /// The host-node's handle and the sub-nodes, apart.\n",
        "    /// The host-node's value, beside its `node`'s.\n"
        "    pub fn get(&self) -> Ref<N::Value>\n    where\n        N: Readable,\n    {\n        self.node.inner.get()\n    }\n\n"
        "    /// The host-node's handle and the sub-nodes, apart.\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "N80", "A sub-graph's `node.subtle_names()` naming none of its sub-nodes",
        "crates/lithia/src/api/handle/node_of.rs",
        "        T::SUBTLE_NAMES\n",
        "        &[]\n",
        "edge", "a_sub_graphs_node_has_everything_about_its_host_node",
    ),
    Mutation(
        "N81", "A capture's `node.try_get()`, `changes()`, `id()` or `subtle_names()` taken for a write, so its body gets a writer edge",
        "crates/macro/src/captures/mod.rs",
        'const NODE_READS: &[&str] = &["get", "try_get", "changes", "site", "state", "error", "id", "subtle_names"];\n',
        'const NODE_READS: &[&str] = &["get", "site", "state", "error"];\n',
        "macro", "a_method_of_a_handles_node_is_a_use_of_the_handle",
    ),
    Mutation(
        "N82", "A typed field's type not given to its node, so a value of an open type, `z: String = \"z\".into()`, "
        "cannot infer it",
        "crates/macro/src/node/fields.rs",
        "                with_option(form, quote!(__lithia_name: (#joined, #field_path) #holds #value #output #key))\n",
        "                { let _ = holds; with_option(form, quote!(__lithia_name: (#joined, #field_path) #value #output #key)) }\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "N83", "A field's node reading its value's kind without first giving it the field's type",
        "crates/macro/src/node/source.rs",
        "                let __lithia_raw = #value;\n                #holds\n                let __lithia_made",
        "                let __lithia_raw = #value;\n                let __lithia_made",
        "macro", "a_typed_fields_value_is_given_the_type_its_field_writes",
    ),
    Mutation(
        "M1", "An optional dependency's attributes emitted without the `cfg_attr` of the features that build it",
        "crates/ecosystem/src/lib.rs",
        "        let feature: Option<String> = optional.then(|| enabling(key, features));\n",
        "        let feature: Option<String> = (optional && false).then(|| enabling(key, features));\n",
        "ecosystem", "an_optional_dependency_adds_its_attributes_under_the_features_that_build_it",
    ),
    Mutation(
        "M2", "An optional dependency a feature names `dep:` taken for one with its own implicit feature",
        "crates/ecosystem/src/lib.rs",
        "    if !named {\n",
        "    if !named || named {\n",
        "ecosystem", "an_optional_dependency_adds_its_attributes_under_the_features_that_build_it",
    ),
    Mutation(
        "M3", "A `workspace = true` dependency not read from the workspace root, so its rename is missed",
        "crates/ecosystem/src/lib.rs",
        "        Some(Value::Boolean(true)) => shared.and_then(|shared: &Table| table(shared, key)),\n",
        "        Some(Value::Boolean(true)) => shared.and(None),\n",
        "ecosystem", "a_workspace_dependency_is_read_from_its_root",
    ),
    Mutation(
        "M4", "A target table's dependency taken as built for every target",
        "crates/ecosystem/src/lib.rs",
        "            tables.push((Some(cfg.trim()), dependencies));\n",
        "            tables.push((Some(cfg.trim()).filter(|_: &&str| false), dependencies));\n",
        "ecosystem", "a_target_table_adds_its_attributes_under_its_cfg",
    ),
    Mutation(
        "M5", "A renamed dependency named by its package rather than its key",
        "crates/ecosystem/src/lib.rs",
        "        out.push(Declared { member, path: format!(\"::{}\", key.replace('-', \"_\")), when });\n",
        "        out.push(Declared { member, path: format!(\"::{}\", package.replace('-', \"_\")), when });\n",
        "ecosystem", "a_renamed_dependency_is_named_by_its_key",
    ),
    Mutation(
        "M6", "A dependency several tables declare emitted once per table, so its derive conflicts with itself",
        "crates/ecosystem/src/lib.rs",
        "        match merged.iter_mut().find(same) {\n",
        "        match merged.iter_mut().find(same).filter(|_: &&mut (&'static EcosystemCrate, String, Vec<Option<String>>)| false) {\n",
        "ecosystem", "a_target_table_adds_its_attributes_under_its_cfg",
    ),
    Mutation(
        "E1", "A poll that emitted leaving a run that took over propagation windows protected",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "        if matches!(outcome, PollOutcome::Suspended { emitted: true }) {\n"
        "            protection_ends(",
        "        if false {\n"
        "            protection_ends(",
        "edge", "an_emit_ends_the_protection_of_a_run_that_took_over",
    ),
    Mutation(
        "E2", "A write to a feed's own value stopping no block that has outputs (spec §3.7 rule 4, §8)",
        "crates/lithia/src/engine/protocol/write.rs",
        "                if node.has_body() {\n",
        "                if node.has_body() && !node.has_outputs() {\n",
        "edge", "a_write_to_a_feeds_own_value_stops_it_though_it_emits_its_outputs_alone",
    ),
    Mutation(
        "E3", "A macro before an emit is taken as never leaving the body",
        "crates/parsing/src/syntax/exits.rs",
        "        if !stays || self.leaves(mac.tokens.clone()) {",
        "        if false {",
        "macro", "outputs_emitted_before_any_way_out_are_never_pending",
    ),
    Mutation(
        "E5", "An emit from a run superseded already landing, so a body that lost its run still writes its outputs "
        "(spec §3.7 rule 2)",
        "crates/lithia/src/engine/graph/node.rs",
        "        !run.is_cancelled()\n"
        "            && self.scheduling().current_run.load(Ordering::SeqCst) == run.id()\n",
        "        (run.is_cancelled() || true)\n"
        "            && self.scheduling().current_run.load(Ordering::SeqCst) >= run.id()\n",
        "edge", "an_emit_from_a_superseded_run_is_refused_when_made",
    ),
    Mutation(
        "E14", "An item landing though a keyed refresh replaced its block while it was compared: its run asked "
        "whether it is still the node's only before its comparators ran (spec §7.3 item 4, §8)",
        "crates/lithia/src/engine/graph/node.rs",
        "        if run.map_or(!node.visible_state_of(written).is_ghost(), |run: &RunControl| node.is_current(run)) {\n",
        "        if run.map_or(!node.visible_state_of(written).is_ghost(), |run: &RunControl| node.is_current(run)) || true {\n",
        "edge", "a_block_replaced_while_its_value_is_compared_lands_nothing",
    ),
    Mutation(
        "E16", "A write letting go of its copy of a comparator under the write lock, the last one where a refresh has "
        "replaced it, so what its closure owns drops there (spec §10.3)",
        "crates/lithia/src/engine/protocol/write.rs",
        "            let written: Written = self.land(current, &mut next, equals.as_ref(), &mut displaced);\n",
        "            let written: Written = self.land(current, &mut next, equals.as_ref(), &mut displaced);\n"
        "            drop(equals.take());\n",
        "lib", "a_comparator_replaced_while_a_write_compares_drops_once_the_write_lock_is_released",
        more=(("        let equals: Option<Equals<K>>;\n", "        let mut equals: Option<Equals<K>>;\n"),),
    ),
    Mutation(
        "E17", "A write giving up its value before the node's comparator has compared it, so one that panics drops the "
        "value under the write lock (spec §10.3)",
        "crates/lithia/src/engine/protocol/write.rs",
        "                let comparison: Option<Comparison> = next.as_ref().map(|value: &K| -> Comparison {\n",
        "                let mut taken: Option<K> = next.take();\n"
        "                let next: &mut Option<K> = &mut taken;\n"
        "                let comparison: Option<Comparison> = next.as_ref().map(|value: &K| -> Comparison {\n",
        "lib", "a_comparator_replaced_while_a_write_compares_drops_once_the_write_lock_is_released",
    ),
    Mutation(
        "E18", "A write of an output giving up its value before the output's comparator has compared it, so one that "
        "panics drops the value under the write lock (spec §10.3)",
        "crates/lithia/src/engine/graph/outputs.rs",
        "        // Compared where it is: a comparator that panics leaves it with the caller (spec §10.3).\n",
        "        let mut taken: Option<T> = next.take();\n"
        "        let next: &mut Option<T> = &mut taken;\n",
        "lib", "a_value_whose_outputs_comparator_panics_drops_once_the_write_lock_is_released",
    ),
    Mutation(
        "E6", "A stream of an output flagging its host-node's own streams, so the host's changes take their sender's lock",
        "crates/lithia/src/api/handle/changes.rs",
        "subscribe(&mut cell.visible_state.changes.lock(), None);",
        "subscribe(&mut cell.visible_state.changes.lock(), Some(&host.visible_state().streamed));",
        "lib", "a_stream_of_an_output_flags_only_the_output",
    ),
    Mutation(
        "E7", "An output's write stamped after its value lands, so a run reads the value before its stamp",
        "crates/lithia/src/engine/graph/outputs.rs",
        "        let (previous, taken): (Option<Arc<T>>, Stamp) = self.value.replace_then(next.take(), stamp);\n",
        "        let previous: Option<Arc<T>> = self.value.replace(next.take());\n        let taken: Stamp = stamp();\n",
        "loom", "a_write_to_an_output_read_as_it_lands_reaches_the_end_of_the_chain",
    ),
    Mutation(
        "E8", "An emit equal to its output's value leaving a run that took over propagation windows protected, "
        "so a body that never ends is never superseded again (spec §7.3 item 4)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "        if matches!(outcome, PollOutcome::Suspended { emitted: true }) {\n"
        "            protection_ends(",
        "        if matches!(outcome, PollOutcome::Suspended { emitted: true }) && own_stamp.is_some() {\n"
        "            protection_ends(",
        "edge", "an_emit_of_its_outputs_own_value_ends_the_protection_of_a_run_that_took_over",
    ),
    Mutation(
        "E12", "An emit of a source host-node's creation run refused inside a closure the node was made in (spec §6.1)",
        "crates/lithia/src/engine/run/emit.rs",
        "assert_no_closure_since(outside, ",
        "assert_no_closure_since(0 * outside, ",
        "edge", "a_source_host_node_is_created_inside_closures_that_may_not_write",
    ),
    Mutation(
        "E13", "A write leaving in place the load it drops, which lands over it once it is there (spec §3.6, §3.7 rule 4)",
        "crates/lithia/src/engine/graph/visible_state.rs",
        "        self.succeed(phase::PENDING | phase::FAILED | phase::AWAITS_FIRST_VALUE);\n"
        "        self.let_go(&mut awaited)\n",
        "        self.succeed(phase::PENDING | phase::FAILED | phase::AWAITS_FIRST_VALUE);\n"
        "        let _ = &mut awaited;\n"
        "        DroppedLoads::default()\n",
        "edge", "a_write_from_outside_drops_what_that_output_awaits_and_no_other",
    ),
    Mutation(
        "E10", "Input that waits for a run that took over superseding it before the poll that emitted has "
        "released, so input that never pauses starves the readers and `flush` (spec §7.3 item 4)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "    let first: bool = !control.first_release_done();\n"
        "    // What an earlier run left",
        "    let first: bool = !control.first_release_done();\n"
        "    if matches!(outcome, PollOutcome::Suspended { emitted: true }) {\n"
        "        let mut work: AfterUnlock = AfterUnlock::default();\n"
        "        protection_ends(node, &mut node.scheduling().lock(), control.id(), &mut work);\n"
        "        drain(&mut work);\n"
        "    }\n"
        "    // What an earlier run left",
        "edge", "a_host_node_that_suspends_under_input_that_never_pauses_reaches_its_readers",
    ),
    Mutation(
        "E9", "A first poll that emits and suspends leaving its run not under way, so a block freed then warns",
        "crates/lithia/src/engine/run/future.rs",
        "if ended || *polls >= 2 || matches!(polled, Ok(PollOutcome::Suspended { emitted: true })) {",
        "if ended || *polls >= 2 {",
        "edge", "a_block_polled_twice_or_emitting_was_under_way_and_never_warns_when_freed",
    ),
    Mutation(
        "O1", "An emit's own value lost: a node's value left as it was by `emit { node: value }` (spec §3.6)",
        "crates/lithia/src/engine/run/emit.rs",
        "                    let (landed, displaced): (Option<Stamp>, DisplacedOwn) = "
        "node.land_own(value, comparison);\n",
        "                    let _ = (value, comparison);\n"
        "                    let (landed, displaced): (Option<Stamp>, DisplacedOwn) = (None, Box::new(|_| {}));\n",
        "edge", "a_node_emit_is_visible_at_once_and_a_returned_value_follows_it",
    ),
    Mutation(
        "O2", "An emit of a source node's own value landing as a write from outside does, so a block stops "
        "itself (spec §3.6, §8)",
        "crates/lithia/src/engine/graph/node.rs",
        "        (stamp, Box::new(move |runtime: Option<&Handle>| displaced.release(runtime)))\n",
        "        self.scheduling.current_run.advance(std::sync::atomic::Ordering::SeqCst);\n"
        "        (stamp, Box::new(move |runtime: Option<&Handle>| displaced.release(runtime)))\n",
        "edge", "a_block_that_emits_its_node_feeds_it_until_a_write_from_outside_stops_it",
    ),
    Mutation(
        "O3", "An emit of a node's own value not compared by the node's `equals`, as a returned value is (spec §3.6, §6.4)",
        "crates/lithia/src/engine/graph/node.rs",
        "        compare(self, self.body.value(), None, next, equals.as_ref())\n",
        "        let _ = equals;\n"
        "        compare(self, self.body.value(), None, next, None)\n",
        "edge", "a_node_emit_equal_to_the_value_changes_nothing",
    ),
    Mutation(
        "O4", "An effect that emits its `()` itself emitting one more as it returns (spec §3.6)",
        "crates/lithia/src/expand/emitting.rs",
        "impl<R: ReturnsNothing, K> ReturnedValueViaNothing for &&ReturnedValueTarget<R, K> {}\n",
        "impl ReturnedValueViaNothing for &&ReturnedValueTarget<(), u32> {}\n",
        "lib", "a_run_ends_with_a_value_of_its_nodes_type_and_with_nothing_for_unit",
    ),
    Mutation(
        "O5", "An empty output list taken as outputs, so a write no longer stops its node's block (spec §3.7)",
        "crates/parsing/src/hosted.rs",
        "    (!outputs.is_empty()).then_some(outputs)\n",
        "    Some(outputs)\n",
        "macro", "an_empty_output_list_makes_the_node_without_one",
    ),
    Mutation(
        "O6", "A run that ends without an item leaving its node `Pending`, with the error it had (spec §3.4, §3.6)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "        if !is_overtaken(node.scheduling(), slot.id) {\n",
        "        if false {\n",
        "edge", "a_run_that_emits_nothing_leaves_the_value_and_ends_pending_and_an_error",
    ),
    Mutation(
        "O14", "A run that awaits and then ends without an item leaving its node `Pending`, with the error it had "
        "(spec §3.4, §3.6)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "                        PollOutcome::Ended | PollOutcome::Failed => {\n"
        "                            dropped = node.visible_state().body_ended(control.id());\n"
        "                        }\n",
        "                        PollOutcome::Ended | PollOutcome::Failed => {}\n",
        "edge", "a_run_that_awaits_and_then_emits_nothing_ends_pending_and_an_error",
    ),
    Mutation(
        "O11", "A block that emits its value refused as a source node's value, which is no body (spec §3.1)",
        "crates/macro/src/node/hosted.rs",
        "            EmitScan::of_block(&body.block).first.is_some().then_some(&body.block)\n",
        "            (EmitScan::of_block(&body.block).first.is_some() && false).then_some(&body.block)\n",
        "macro", "forms_with_outputs_parse_and_expand",
    ),
    Mutation(
        "O13", "A block run in the call taken for an async one by what a macro call holds, its name or an `.await` in it "
        "(spec §4.6)",
        "crates/macro/src/node/mod.rs",
        "    let Some(at) = await_in_own_code(&block) else { return Ok(None) };\n",
        "    let Some(at) = lithia_parsing::syntax::awaits(&syn::parse_quote!(#block)) else { return Ok(None) };\n",
        "macro", "a_block_awaits_only_where_its_own_code_does",
    ),
    Mutation(
        "G1", "A load's value landing though a write came while it was polled: asked whether its node still "
        "awaits it only before its poll (spec §3.6)",
        "crates/lithia/src/engine/run/emit.rs",
        "    if !write.lands(node) {\n"
        "        return None;\n",
        "    if matches!(write.by, WrittenBy::Run(_)) && !write.lands(node) {\n"
        "        return None;\n",
        "loom", "a_write_stands_over_a_load_that_arrives_meanwhile",
        elsewhere=(
            (
                "crates/lithia/src/engine/graph/visible_state.rs",
                "map(AwaitedLoads::owner_under_way)?;\n"
                "        let step: LoadStep = AwaitedLoads::gave(&mut awaited, load, gave)?;\n",
                "map(AwaitedLoads::owner_under_way).unwrap_or(LoadOwner::Outside);\n"
                "        let step: LoadStep = AwaitedLoads::gave(&mut awaited, load, gave).unwrap_or_default();\n",
            ),
        ),
    ),
    Mutation(
        "G2", "An emit handing a load over without its node's write lock, so a node disposed meanwhile awaits "
        "it as a ghost (spec §3.6, §10.4)",
        "crates/lithia/src/engine/run/emit.rs",
        "            let _write: MutexGuard<'_, ()> = node.scheduling().write_lock.lock();\n"
        "            node.while_run_is_current(",
        "            node.while_run_is_current(",
        "loom", "a_disposed_node_or_output_awaits_no_load_its_body_hands_over_meanwhile",
    ),
    Mutation(
        "G3", "A load brought from outside without its node's write lock, so a node disposed meanwhile awaits "
        "it as a ghost (spec §3.6, §10.4)",
        "crates/lithia/src/engine/protocol/write.rs",
        "            let _write: MutexGuard<'_, ()> = node.scheduling().write_lock.lock();\n"
        "            if self.visible_state()",
        "            if self.visible_state()",
        "loom", "a_disposed_node_awaits_no_load_brought_meanwhile",
    ),
    Mutation(
        "G4", "A load asked whether it is still awaited before its waker is known, so what drops it in between "
        "wakes nothing and its future is held for good (spec §3.6)",
        "crates/lithia/src/engine/run/load.rs",
        "        self.load.set_waker(cx.waker());\n",
        "",
        "loom", "a_rerun_drops_a_load_as_it_is_first_polled",
        more=(
            (
                "        let since: Stamp = ids::now();\n"
                "        let (polled, emits): (LoadPoll, PolledEmits) = self.poll_value(node, cx);\n",
                "        self.load.set_waker(cx.waker());\n"
                "        let since: Stamp = ids::now();\n"
                "        let (polled, emits): (LoadPoll, PolledEmits) = self.poll_value(node, cx);\n",
            ),
        ),
    ),
    Mutation(
        "G5", "A disposed node's loads left waiting, their futures held for good (spec §10.4)",
        "crates/lithia/src/engine/lifetime/dispose.rs",
        "    node.visible_state().drop_every_load().wake();\n",
        "    let _ = node.visible_state().drop_every_load();\n",
        "edge", "a_disposed_node_drops_the_futures_it_awaits",
    ),
    Mutation(
        "G6", "The own load of a block that ran in the call awaited once its run has let go of the block, so "
        "after a write that took its place, which leaves its node `Pending` for good (spec §7.3 item 5)",
        "crates/lithia/src/engine/graph/async_block.rs",
        "        node.block_begins();\n"
        "        if let StartedCode::Block(",
        "        node.block_begins();\n"
        "        drop(held);\n"
        "        if let StartedCode::Block(",
        "loom", "a_write_to_the_own_value_of_a_block_that_ran_stands_as_its_run_starts",
    ),
    Mutation(
        "G7", "A body's end dropping the node's own value that the code of a load hands over meanwhile (spec §3.7 rule 5)",
        "crates/lithia/src/engine/graph/visible_state.rs",
        "        let mut awaited: MutexGuard<'_, AwaitedLoadsSlot> = self.awaited.lock();\n"
        "        let owner: Option<LoadOwner> = awaited.as_deref().map(AwaitedLoads::owner_of_the_latest);\n",
        "        let owner: Option<LoadOwner> =\n"
        "            self.awaited.lock().as_deref().map(AwaitedLoads::owner_of_the_latest);\n"
        "        let mut awaited: MutexGuard<'_, AwaitedLoadsSlot> = self.awaited.lock();\n",
        "loom", "a_run_that_ends_leaves_the_own_value_a_loads_code_hands_over_meanwhile",
    ),
    Mutation(
        "G8", "A load's task asking whether its load is under way, then waiting with it in another step, so "
        "the one it waits for lands in between and it never starts (spec §3.6)",
        "crates/lithia/src/engine/graph/visible_state.rs",
        "        AwaitedLoads::takes_in(&mut awaited, task)\n",
        "        drop(awaited);\n"
        "        if self.awaits(task.load()) {\n"
        "            return TaskTakenIn::Starts(task);\n"
        "        }\n"
        "        awaited = self.awaited.lock();\n"
        "        AwaitedLoads::takes_in(&mut awaited, task)\n",
        "loom", "the_load_that_waits_starts_once_the_one_let_land_has_landed",
        elsewhere=(
            (
                "crates/lithia/src/engine/graph/load.rs",
                "        if awaited.is_under_way(task.load()) {\n",
                "        if false {\n",
            ),
        ),
    ),
    Mutation(
        "G9", "A run that starts taking the wait of the load before for its own without its lock, so the load, "
        "landing beside it, ends it (spec §3.7 rule 5)",
        "crates/lithia/src/engine/graph/visible_state.rs",
        "        let _awaited: MutexGuard<'_, AwaitedLoadsSlot> = self.awaited.lock();\n"
        "        self.begin_run();\n",
        "        self.begin_run();\n",
        "loom", "a_load_of_the_own_value_that_lands_as_the_next_run_starts_leaves_its_wait",
    ),
    Mutation(
        "G11", "A load landing though a run's end dropped it since its node was asked for it (spec §3.6)",
        "crates/lithia/src/engine/graph/visible_state.rs",
        "map(AwaitedLoads::owner_under_way)?;\n"
        "        let step: LoadStep = AwaitedLoads::gave(&mut awaited, load, gave)?;\n",
        "map(AwaitedLoads::owner_under_way).unwrap_or(LoadOwner::Outside);\n"
        "        let step: LoadStep = AwaitedLoads::gave(&mut awaited, load, gave).unwrap_or_default();\n",
        "lib", "what_a_load_gives_that_was_dropped_meanwhile_changes_nothing",
    ),
    Mutation(
        "G12", "A rerun's load dropping the one that took over from a dropped one, so input that outpaces a "
        "node's loads lands none of them (spec §8, Case BS)",
        "crates/lithia/src/engine/graph/load.rs",
        "        if of_a_rerun && awaited.protected {\n",
        "        if of_a_rerun && awaited.protected && false {\n",
        "edge", "a_load_that_took_over_from_a_dropped_one_lands_and_the_newest_waits_for_it",
    ),
    Mutation(
        "G13", "A run that ends without giving its node's own value leaving it the load of an earlier run, whose value "
        "then lands (spec §3.6)",
        "crates/lithia/src/engine/graph/visible_state.rs",
        "            Some(LoadOwner::Run(of)) if of == run => self.show_pending_beside(&awaited),\n",
        "            Some(LoadOwner::Run(_)) => self.show_pending_beside(&awaited),\n",
        "edge", "a_run_that_ends_without_the_own_value_drops_the_loads_of_the_runs_before",
    ),
    Mutation(
        "G14", "The load that waited not started once the one it waited for has landed, so its output is "
        "`Pending` for good (spec §8)",
        "crates/lithia/src/engine/run/load.rs",
        "|written: &mut Written| written.next.take());\n",
        "|written: &mut Written| written.next.take()).filter(|_: &Box<LoadTask>| false);\n",
        "edge", "a_load_that_took_over_from_a_dropped_one_lands_and_the_newest_waits_for_it",
    ),
    Mutation(
        "G15", "A dropped load's task not woken, so its future is held until something else wakes it (spec §3.6)",
        "crates/lithia/src/engine/graph/load.rs",
        "            load.wake();\n",
        "            let _ = &load;\n",
        "edge", "a_refreshed_async_node_stops_its_old_block",
    ),
    Mutation(
        "G16", "A load brought to an output from outside taken for a run's, so that a run's load in its place holds back "
        "the next run's (spec §9.2)",
        "crates/lithia/src/engine/protocol/write.rs",
        "visible.await_load(load.clone(), LoadOwner::Outside)",
        "visible.await_load(load.clone(), "
        "LoadOwner::Run(node.scheduling().current_run.load(std::sync::atomic::Ordering::SeqCst)))",
        "edge", "a_run_s_load_over_one_from_outside_gives_way_to_the_next_run_s",
    ),
    Mutation(
        "G17", "An equal write from outside leaving what feeds its node, whose value then lands over it (spec "
        "§3.7 rule 4, §7.3 item 5)",
        "crates/lithia/src/engine/protocol/write.rs",
        "                match self.block() {\n"
        "                    Some(block) => landing::replace_block(node.as_node(), block, displaced, succeed),\n",
        "                let equal: bool = comparison.as_ref().is_some_and(|comparison: &Comparison| "
        "comparison.equal);\n"
        "                match self.block() {\n"
        "                    Some(_) if equal => succeed(displaced),\n"
        "                    Some(block) => landing::replace_block(node.as_node(), block, displaced, succeed),\n",
        "edge", "an_equal_write_from_outside_stops_what_feeds_its_node",
        elsewhere=(
            (
                "crates/lithia/src/engine/graph/landing.rs",
                "    equal: bool,\n",
                "    pub(crate) equal: bool,\n",
            ),
        ),
    ),
    Mutation(
        "G18", "A child's resilience looking at the host-node of an output it reads, so an output that failed "
        "alone fails no child (spec §9.2)",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "        let visible: &VisibleState = parent.visible_state_of(output);\n",
        "        let _: Option<u32> = output;\n"
        "        let visible: &VisibleState = parent.visible_state();\n",
        "edge", "an_output_that_failed_alone_fails_the_children_that_depend_on_it",
    ),
    Mutation(
        "G19", "A load its runtime's shutdown drops leaving its node `Pending` for good (spec §11.3)",
        "crates/lithia/src/engine/run/load.rs",
        "LoadPoll::Ended(self.fail(node, \"runtime shut down\".to_string()));",
        "LoadPoll::Ended(None);",
        "edge", "a_load_runs_on_the_callers_runtime_or_the_nodes_and_fails_with_its_runtime",
    ),
    Mutation(
        "G20", "An emitted load landing with no writers, so a loop through it goes on for good (spec §7.4)",
        "crates/lithia/src/engine/run/load.rs",
        "        LoadOrigin { run: Some(run.clone()), scope: run.scope(), windows, writer:",
        "        let windows: ServedPropagationWindows = windows\n"
        "            .into_iter()\n"
        "            .map(|(window, _): (_, crate::engine::graph::sets::WriterSet)| (window, Default::default()))\n"
        "            .collect();\n"
        "        LoadOrigin { run: Some(run.clone()), scope: run.scope(), windows, writer:",
        "edge", "a_loop_through_an_emitted_load_is_cut_as_one_through_an_await",
    ),
    Mutation(
        "G21", "A load called in a body landing with no writers, so a body that loads a node it reads reruns "
        "for good (spec §7.4)",
        "crates/lithia/src/engine/run/load.rs",
        "                Some((node, served)) => (run.scope(), served, Some(node.identity().writer)),\n",
        "                Some(_) => (run.scope(), ServedPropagationWindows::new(), None),\n",
        "edge", "a_load_in_a_body_of_a_node_it_reads_is_cut_as_an_await_and_a_set_are",
    ),
    Mutation(
        "G22", "A node's failed load reaching the readers of its state alone, so no child looks at its "
        "resilience (spec §9.2)",
        "crates/lithia/src/engine/protocol/deliver.rs",
        "        if sub_nodes.names_an_error() {\n",
        "        if false {\n",
        "edge", "outputs_that_fail_with_their_node_by_its_parents_are_restored_with_it",
    ),
    Mutation(
        "G23", "A node keeping its last run when its parents fail it though the load of an output had failed, so the output "
        "is restored `Ready` with a value from before that load (spec §9.2)",
        "crates/lithia/src/engine/graph/fed_by_body.rs",
        "self.visible_state().failed_by_itself()\n"
        "            || self.outputs_failing_with_the_host().any(VisibleState::failed_by_itself)",
        "self.visible_state().failed_by_itself()",
        "edge", "an_output_whose_load_had_failed_loads_again_once_the_parents_that_failed_its_node_recover",
    ),
    Mutation(
        "G54", "What the code of a load hands over awaited though the load was dropped meanwhile, by the end of a "
        "later run, so its node is `Pending` for ever (spec §3.6)",
        "crates/lithia/src/engine/run/emit.rs",
        "visible.await_load_beside(by, load.clone()),",
        "visible\n"
        "                            .await_load_beside(by, load.clone())\n"
        "                            .or_else(|| Some(visible.await_load(load.clone(), owner))),",
        "loom", "a_load_whose_code_hands_the_next_over_as_a_later_run_ends_without_the_own_value_hands_over_nothing",
    ),
    Mutation(
        "G55", "A load that waited for another first polled in no window, so the reader of what the two are for runs "
        "before its value where that is there at once (spec §7.2)",
        "crates/lithia/src/engine/run/load.rs",
        "        (hold(node, self.load.output, &windows), closes)\n",
        "        (HeldWindows::default(), closes)\n",
        "loom", "a_load_that_waited_is_first_polled_in_the_window_the_one_before_it_lands_in",
    ),
    Mutation(
        "G56", "A change a run took in waiting for the run alone, so its window settles before the first poll of a load "
        "the run handed over (spec §7.2)",
        "crates/lithia/src/engine/graph/scheduling/run_slot.rs",
        "        if of_the_first_polls.is_none() || of_a_run",
        "        if of_the_first_polls.is_none() || of_a_run.is_none() || of_a_run",
        "loom", "a_write_a_run_took_in_waits_for_the_first_poll_of_its_load",
    ),
    Mutation(
        "G57", "A poll that hands loads over counting as a first poll due no longer than until the first of them is taken "
        "in, so a change that joins the run between is released before the load's first poll (spec §7.2)",
        "crates/lithia/src/engine/run/load.rs",
        "    let (tasks, held): (Vec<LoadTask>, HeldWindows) =\n"
        "        take_in(node, &Arc::new(LoadOrigin::of_an_emit(node, run)), loads, &windows);\n"
        "    let mut work: AfterUnlock = AfterUnlock::default();\n"
        "    first_poll_is_due_no_more(node, &mut work);\n",
        "    let mut work: AfterUnlock = AfterUnlock::default();\n"
        "    first_poll_is_due_no_more(node, &mut work);\n"
        "    let (tasks, held): (Vec<LoadTask>, HeldWindows) =\n"
        "        take_in(node, &Arc::new(LoadOrigin::of_an_emit(node, run)), loads, &windows);\n",
        "loom", "a_write_a_run_took_in_waits_for_the_first_poll_of_its_load",
    ),
    Mutation(
        "G58", "A superseded run that panics dropping the loads of that poll, which leaves their outputs waiting for "
        "loads that never start (spec §3.7 rule 5, §9.1)",
        "crates/lithia/src/engine/run/future.rs",
        "    let outcome: PollOutcome = polled.unwrap_or_else(|panic: PanicPayload| {\n",
        "    let loads: Vec<UnstartedLoad> = if polled.is_err() { Vec::new() } else { loads };\n"
        "    let outcome: PollOutcome = polled.unwrap_or_else(|panic: PanicPayload| {\n",
        "edge", "a_load_that_took_over_goes_on_though_its_superseded_run_panics",
    ),
    Mutation(
        "G59", "Whether a run that panicked drops its poll's loads asked apart from whether it failed its node, so one "
        "superseded between the two leaves its output waiting for a load that never starts (spec §3.7 rule 5, §9.1)",
        "crates/lithia/src/engine/run/future.rs",
        "    let outcome: PollOutcome = polled.unwrap_or_else(|panic: PanicPayload| {\n",
        "    let drops: bool = polled.is_err() && node.is_current(control);\n"
        "    let loads: Vec<UnstartedLoad> = if drops { Vec::new() } else { loads };\n"
        "    let outcome: PollOutcome = polled.unwrap_or_else(|panic: PanicPayload| {\n",
        "loom", "a_run_that_panics_as_it_is_superseded_leaves_no_output_waiting_for_good",
    ),
    Mutation(
        "G60", "The windows a load held through its first poll let go of as a later one drops it, so a flush returns with "
        "a value older than its write (spec §3.6, §7.2)",
        "crates/lithia/src/engine/graph/load.rs",
        "        dropped.loads.extend(awaited.waiting.take());\n",
        "        dropped.loads.extend(awaited.waiting.take());\n"
        "        dropped.held = std::mem::take(&mut awaited.held);\n",
        "loom", "a_load_dropped_before_its_first_poll_leaves_its_windows_to_the_one_in_its_place",
    ),
    Mutation(
        "G61", "A load that waits for one in its first poll holding no window open, so a flush returns before either, "
        "both there at once (spec §7.3 item 4)",
        "crates/lithia/src/engine/graph/load.rs",
        "        match slot.as_deref_mut().filter(|awaited: &&mut AwaitedLoads| awaited.holds_windows()) {\n",
        "        let holds = |awaited: &&mut AwaitedLoads| awaited.holds_windows() && awaited.waiting.is_none();\n"
        "        match slot.as_deref_mut().filter(holds) {\n",
        "loom", "a_load_that_waits_for_one_in_its_first_poll_holds_its_windows",
    ),
    Mutation(
        "G62", "The windows an output holds let go of with a value the code of its load emits, though the load's first "
        "poll goes on, so one dropped then settles them before the next (spec §3.6, §7.2)",
        "crates/lithia/src/engine/graph/load.rs",
        "        if self.holds_windows() { self.held.shared() } else { std::mem::take(&mut self.held) }\n",
        "        std::mem::take(&mut self.held)\n",
        "edge", "a_load_dropped_in_its_first_poll_leaves_its_windows_to_what_takes_its_place",
    ),
    Mutation(
        "G63", "The windows that waited for a load let go of without the value that took its place, so a reader sees it "
        "only in a later window (spec §3.6, §7.2)",
        "crates/lithia/src/engine/protocol/first_poll.rs",
        "            deliver_item(&windows, item);\n",
        "            let _ = (&windows, item);\n",
        "edge", "a_value_that_takes_the_place_of_a_load_reaches_the_windows_that_waited_for_it",
    ),
    Mutation(
        "G65", "A new child not framed for what waits for its parent's first poll alone, so that window settles before "
        "the child has seen its change (spec §7.2)",
        "crates/lithia/src/engine/protocol/link.rs",
        "                        .chain(waiting)\n",
        "                        .chain(waiting.take(0))\n",
        "loom", "a_reader_made_while_a_write_waits_for_a_first_poll_is_framed_for_it",
    ),
    Mutation(
        "G66", "A freed node keeping the tokens of what waits for its load's first poll, so that window never settles "
        "(spec §10.1)",
        "crates/lithia/src/engine/lifetime/teardown.rs",
        "        for served in std::mem::take(&mut runs.handover).into_iter().chain(waiting) {\n",
        "        for served in std::mem::take(&mut runs.handover).into_iter().chain(waiting.into_iter().take(0)) {\n",
        "loom", "a_node_let_go_of_while_a_write_waits_for_a_first_poll_settles_it",
    ),
    Mutation(
        "G67", "What a load's code writes delivered in the windows of another output's load that it dropped, not its own, "
        "so a flush of its scope returns before the readers have run (spec §7.3 item 3)",
        "crates/lithia/src/engine/protocol/first_poll.rs",
        "            held.output == output && std::ptr::addr_eq(held.node.as_ptr(), Arc::as_ptr(node))\n",
        "            (held.output == output || true) && std::ptr::addr_eq(held.node.as_ptr(), Arc::as_ptr(node))\n",
        "edge", "a_write_beside_an_emit_that_drops_a_load_goes_out_in_the_windows_of_its_own_code",
    ),
    Mutation(
        "G68", "What a load's code does losing the owed run it brought as it reached a node, whose value stays behind its "
        "inputs (spec §7.2)",
        "crates/lithia/src/engine/protocol/batch.rs",
        "        self.owed_runs.extend(owed_runs);\n",
        "        let _ = owed_runs;\n",
        "edge", "a_load_whose_code_reaches_its_node_starts_the_run_it_owes",
    ),
    Mutation(
        "G69", "A node that declines a run keeping what the run would have served, and what waits for its load's first "
        "poll, so those windows never settle (spec §7.2)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "                (runs.owes_a_run, runs.ran_at) = (true, Stamp::NONE);\n"
        "                close_served(node, sched, served, work);\n",
        "                (runs.owes_a_run, runs.ran_at) = (true, Stamp::NONE);\n"
        "                let _ = served;\n",
        "loom", "a_run_declined_while_a_write_waits_for_a_first_poll_leaves_nothing_open",
    ),
    Mutation(
        "G70", "What the code of a dropped load emits landing in an output the load is not for (spec §3.6)",
        "crates/lithia/src/engine/run/emit.rs",
        "                        && node.visible_state_of(load.output).awaits_from(load, LoadOwner::Run(current))\n",
        "                        && std::mem::size_of_val(load) != 0\n",
        "edge", "a_dropped_loads_code_writes_to_no_output",
    ),
    Mutation(
        "G71", "A starting run leaving what waits for the last run's loads alone to them, so a node below misses what "
        "it serves of the same window (spec §7.2)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "                .filter(|_: &&mut FirstPollsDue| !served.is_empty())\n",
        "                .filter(|_: &&mut FirstPollsDue| false)\n",
        "edge", "a_run_takes_over_what_waits_for_the_first_poll_of_an_earlier_run_s_load",
    ),
    Mutation(
        "G72", "A first poll's end releasing a window that is open again apart from its entry, so the node's children "
        "are lost to the release to come (spec §7.2)",
        "crates/lithia/src/engine/protocol/first_poll.rs",
        "        released += usize::from(release_or_fold(&mut runs.entries, node, &record, since, work));\n",
        "        work.release(Release::unaddressed(node, &record, since));\n        released += 1;\n",
        "edge", "a_first_poll_that_ends_as_its_node_waits_again_leaves_the_release_to_the_run_to_come",
    ),
    Mutation(
        "G73", "A load's task holding its node uncounted as it lands, so `settled` returns while it still does "
        "(spec §10.1)",
        "crates/lithia/src/engine/run/load.rs",
        "        let Some(node) = RunTaskReference::upgrade(&self.node) else {\n",
        "        let Some(node) = self.node.upgrade() else {\n",
        "edge", "settled_waits_until_a_load_s_task_has_let_go_of_its_node",
    ),
    Mutation(
        "G86", "A load's task taking its node again to bring it to rest, so `settled` returns before that (spec §10.1, §10.5)",
        "crates/lithia/src/engine/run/load.rs",
        "        if polled.is_ready() {\n            last_item::come_to_rest(&node);\n        }\n",
        "        drop(node);\n        if polled.is_ready()\n"
        "            && let Some(node) = RunTaskReference::upgrade(&self.node)\n        {\n"
        "            last_item::come_to_rest(&node);\n        }\n",
        "edge", "settled_waits_until_a_load_that_landed_has_its_node_at_rest",
    ),
    Mutation(
        "G74", "A write of a node's own value dropping what a block that never started handed to its outputs, which stay "
        "`Pending` for good (spec §3.6, §3.7 rule 4)",
        "crates/lithia/src/engine/graph/landing.rs",
        "    in_place.take_over_loads(node, &mut displaced.overtaken_block, false);\n",
        "",
        "edge", "a_write_of_the_own_value_before_the_block_starts_leaves_what_the_outputs_await",
    ),
    Mutation(
        "G75", "A refresh dropping what the block it replaces, which never started, handed to an output the new one emits "
        "nothing to (spec §3.7 rule 5, §10.1)",
        "crates/lithia/src/engine/graph/async_block.rs",
        "        in_place.take_over_loads(node, &mut replaced, own_goes_on);\n",
        "        let _ = &mut replaced;\n",
        "loom", "a_block_refreshed_before_it_starts_leaves_its_outputs_what_they_await",
    ),
    Mutation(
        "G76", "The code of a load whose block a later one replaced before it started emitting to the host-node's other "
        "outputs (spec §3.6)",
        "crates/lithia/src/engine/run/emit.rs",
        "node.visible_state_of(load.output).awaits_from(load, LoadOwner::Run(current))",
        "node.visible_state_of(load.output).awaits(load)",
        "edge", "a_write_of_the_own_value_before_the_block_starts_leaves_what_the_outputs_await",
    ),
    Mutation(
        "G25", "A body that panics leaving its node's own value to a load of an earlier run, which lands though the last run "
        "gave none (spec §3.7 rule 5, §9.1)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "                        PollOutcome::Ended | PollOutcome::Failed => {\n"
        "                            dropped = node.visible_state().body_ended(control.id());\n"
        "                        }\n",
        "                        PollOutcome::Ended => {\n"
        "                            dropped = node.visible_state().body_ended(control.id());\n"
        "                        }\n"
        "                        PollOutcome::Failed => {}\n",
        "edge", "a_run_that_ends_without_the_own_value_drops_the_loads_of_the_runs_before",
    ),
    Mutation(
        "G26", "A refresh by a block that emits dropping the value the block emitted as it ran (spec §3.6, §10.1)",
        "crates/lithia/src/engine/protocol/reclaim.rs",
        "    if let Some(value) = own {\n",
        "    if let Some(value) = own.filter(|_: &K| false) {\n",
        "edge", "a_keyed_block_that_emits_loads_again_only_where_its_captures_changed",
    ),
    Mutation(
        "G27", "A node refreshed by a block that ran keeping the captures of the block before, so the next "
        "equal creation loads again (spec §4.7)",
        "crates/lithia/src/engine/protocol/reclaim.rs",
        "    let old: Option<CapturedComparisonInputs> = match node.keyed() {\n"
        "        Some(keyed) => ",
        "    let old: Option<CapturedComparisonInputs> = match node.keyed() {\n"
        "        Some(_) if node.is_async_source() => Some(inputs),\n"
        "        Some(keyed) => ",
        "edge", "a_keyed_block_that_emits_loads_again_only_where_its_captures_changed",
    ),
    Mutation(
        "G28", "A run entering `Pending` before its node's run id moves to it, so a load of the run before that "
        "lands in between ends its wait (spec §3.7 rule 5)",
        "crates/lithia/src/engine/graph/parts.rs",
        "        // Before `Pending`: a load of the run before that lands after it leaves the wait, "
        "which is this run's.\n"
        "        let id: RunId = node.scheduling().current_run.advance(Ordering::SeqCst);\n"
        "        node.body_begins();\n",
        "        node.body_begins();\n"
        "        let id: RunId = node.scheduling().current_run.advance(Ordering::SeqCst);\n",
        "loom", "a_load_of_the_own_value_that_lands_as_the_next_run_starts_leaves_its_wait",
    ),
    Mutation(
        "G30", "The task of a load replaced meanwhile dropped with the lock of its node's loads held, which it asks "
        "for as it drops: the step waits for itself (spec §3.6)",
        "crates/lithia/src/engine/graph/visible_state.rs",
        "        AwaitedLoads::takes_in(&mut awaited, task)\n",
        "        match AwaitedLoads::takes_in(&mut awaited, task) {\n"
        "            TaskTakenIn::Dropped(task) => {\n"
        "                drop(task);\n"
        "                TaskTakenIn::Waits\n"
        "            }\n"
        "            taken => taken,\n"
        "        }\n",
        "loom", "a_load_from_outside_stands_over_one_that_is_given_its_task_meanwhile",
    ),
    Mutation(
        "G79", "A window closed as a parent fails a node whose run is still in its first poll, so `flush` returns before that poll "
        "has ended (spec §7.2, During a run)",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "            if !join_run(node, sched, window, work) {\n",
        "            if true {\n",
        "edge", "flush_waits_for_a_successor_in_its_first_poll_whose_node_a_parent_fails",
    ),
    Mutation(
        "G80", "A node failed between the two steps that end its first poll releasing its children without stabilizing the "
        "failure, which no release brings them then (spec §7.6, State and error stamps)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "            let joined: Stamp = if first { node.stabilize() } else { Stamp::NONE };\n",
        "            let joined: Stamp = Stamp::NONE;\n",
        "loom", "a_node_failed_by_a_parent_as_its_first_poll_suspends_tells_its_children",
    ),
    Mutation(
        "G83", "An output that fails with its host-node keeping an earlier error than the node ends with, where two "
        "failures of the node meet (spec §9.2)",
        "crates/lithia/src/engine/graph/fed_by_body.rs",
        "            if is_the_same(self.failure().as_deref(), failure.as_deref()) {\n",
        "            if self.failure().is_some() == failure.is_some() {\n",
        "loom", "a_load_of_the_own_value_that_fails_as_a_parent_fails_its_node_is_loaded_again_on_recovery",
    ),
    Mutation(
        "G84", "A disposed node counting the edges its parents and creator once gave it as support of its outputs' "
        "readers (spec §10.4)",
        "crates/lithia/src/engine/lifetime/support/counts.rs",
        "    if node.visible_state().is_ghost() {\n        node.lifetime().supporting_writers()\n",
        "    if false {\n        node.lifetime().supporting_writers()\n",
        "lib", "a_node_that_writes_a_ghosts_living_output_supports_its_readers",
    ),
    Mutation(
        "G85", "An output held by its own handle supporting nothing once its host-node is disposed of (spec §10.4)",
        "crates/lithia/src/engine/lifetime/support/edges.rs",
        "    let supports: bool = held && host.visible_state().is_ghost();\n",
        "    let supports: bool = false && held && host.visible_state().is_ghost();\n",
        "lib", "a_ghosts_living_output_supports_its_readers_while_it_is_held_itself",
    ),
    Mutation(
        "G87", "A reflow of a host-node rerunning the readers of its outputs, which are nodes of their own (spec §7.6)",
        "crates/lithia/src/engine/graph/node.rs",
        "        let parts: u8 = if self.named_outputs().is_some() { 0 } else { self.visible_state().stamps.parts() };\n",
        "        let parts: u8 = match self.named_outputs() {\n"
        "            Some(outputs) => outputs.cells.len() as u8,\n"
        "            None => self.visible_state().stamps.parts(),\n"
        "        };\n",
        "edge", "a_reflow_of_a_host_node_reruns_no_reader_of_an_output_that_stays_as_it_was",
    ),
    Mutation(
        "G88", "What the maker of a keyed source node gives compared with what the node holds, not with what it gave "
        "last, so a write from outside goes as the maker runs again (spec §4.7)",
        "crates/lithia/src/engine/protocol/write.rs",
        "        let last: Option<AnyValue> = keyed.last_given.lock().value(self.output_index());\n",
        "        let last: Option<AnyValue> = self.cell().load().map(|held: Ref<K>| -> AnyValue { Arc::new(held) });\n",
        "edge", "a_write_from_outside_stays_until_the_maker_gives_another_value",
    ),
    Mutation(
        "G89", "A handle that the maker of a keyed source node reads to make a load compared by its node, so the load of a "
        "value replaced since stays (spec §4.7)",
        "crates/lithia/src/expand/keyed.rs",
        "            HandleComparison::ByHeldValue => Some(self.0.__lithia_held_stamp()),\n",
        "            HandleComparison::ByHeldValue => None,\n",
        "edge", "a_load_starts_again_only_as_what_it_is_made_from_changed",
    ),
    Mutation(
        "G90", "A load that the maker of a keyed source node gives again taken for another, so each run of the maker starts "
        "it and what was written since is lost (spec §4.7)",
        "crates/lithia/src/engine/protocol/reclaim.rs",
        "    let same: bool = last.same(made_of);\n",
        "    let same: bool = last.same(made_of) && false;\n",
        "edge", "a_load_starts_again_only_as_what_it_is_made_from_changed",
    ),
    Mutation(
        "G91", "A load given again beside one that starts left to the run that gave it first, so what its code emits to "
        "another output is refused (spec §3.6, §4.7)",
        "crates/lithia/src/engine/graph/async_block.rs",
        "            node.loads_go_on_for(before, run);\n",
        "            let _ = before;\n",
        "edge", "the_code_of_a_load_that_goes_on_still_emits_elsewhere",
    ),
    Mutation(
        "G92", "What the code of another load handed to a keyed source node itself left to the run before, so a block that "
        "starts a load for an output ends it (spec §3.6, §4.7)",
        "crates/lithia/src/engine/graph/load.rs",
        "            || latest.owner == LoadOwner::Run(run) && given_again.contains(given_through)\n",
        "            || latest.owner == LoadOwner::Run(run) && given_again.contains(given_through) && false\n",
        "edge", "a_load_that_another_loads_code_gave_the_node_goes_on",
    ),
    Mutation(
        "G93", "A load that a keyed source node's maker ended by giving nothing noted as given still, so it never starts "
        "again (spec §4.7)",
        "crates/lithia/src/engine/protocol/reclaim.rs",
        "        if was_given {\n",
        "        if was_given && false {\n",
        "edge", "a_load_that_has_ended_starts_again_as_it_is_given_again",
    ),
    Mutation(
        "G94", "What the maker of a keyed source node gave last taken out while it is compared, so a comparator that panics "
        "loses it and the maker's next run writes over what was written since (spec §4.7)",
        "crates/lithia/src/engine/protocol/write.rs",
        "        let is_the_same: bool = last\n",
        "        drop(keyed.last_given.lock().note(self.output_index(), LastGiven::Nothing));\n"
        "        let is_the_same: bool = last\n",
        "edge", "a_comparator_that_panics_loses_nothing_the_maker_gave",
    ),
    Mutation(
        "G95", "A store settled once its host-node is, whatever its fields still load (spec §3.7)",
        "crates/lithia/src/api/sub_graph/mod.rs",
        "        self.subs.__lithia_each_node(each);\n",
        "        if false {\n            self.subs.__lithia_each_node(each);\n        }\n",
        "edge", "a_store_has_settled_once_each_of_its_fields_has",
    ),
    Mutation(
        "G96", "A field whose record lies apart from its host-node's goes on as that fails, whatever its `resilience` "
        "(spec §3.7, §9.2)",
        "crates/lithia/src/engine/protocol/batch.rs",
        "if sub_nodes.names_an_error() { node.fields_follow_the_host() } else { Vec::new() };",
        "if false { node.fields_follow_the_host() } else { Vec::new() };",
        "edge", "a_field_of_a_store_with_a_key_fails_as_its_output_does",
    ),
    Mutation(
        "G97", "A field that awaits its value, failed by its host-node before its block starts, recovers as it starts "
        "(spec §9.2)",
        "crates/lithia/src/engine/graph/async_block.rs",
        "        node.block_begins();\n",
        "        node.body_begins();\n",
        "edge", "an_awaited_field_made_beside_a_failed_host_node_stays_failed_as_its_block_starts",
    ),
    Mutation(
        "G98", "What the code of an output's load gives the node itself landed as the next run starts, whose wait it ends, "
        "as it was decided before the scheduling lock was held (spec §3.4, §8)",
        "crates/lithia/src/engine/run/emit.rs",
        "                let _no_run_starts: Option<SchedulingLockGuard<'_>> =\n"
        "                    (self.output.is_none() && node.is_derived()).then(|| node.scheduling().lock());\n"
        "                return self.lands(node).then(value_is_there);\n",
        "                let lands: bool = self.lands(node);\n"
        "                let _no_run_starts: Option<SchedulingLockGuard<'_>> =\n"
        "                    (self.output.is_none() && node.is_derived()).then(|| node.scheduling().lock());\n"
        "                return lands.then(value_is_there);\n",
        "loom", "a_load_that_gives_the_own_value_as_the_next_run_starts_leaves_its_wait",
    ),
    Mutation(
        "G99", "A load given again left to the run that gave it first as the block writes its node, so what its code emits to "
        "another output is refused (spec §3.6, §4.7)",
        "crates/lithia/src/engine/protocol/write.rs",
        "                node.loads_go_on_for(before, node.scheduling().current_run.load(Ordering::SeqCst));\n",
        "                let _ = (node, before);\n",
        "edge", "the_code_of_a_load_given_again_emits_elsewhere_beside_another_value",
    ),
    Mutation(
        "G100", "A load brought from outside to a keyed node dropped as its maker makes it again with an async block, which "
        "leaves an output's (spec §4.7, §8)",
        "crates/lithia/src/engine/graph/async_block.rs",
        "                dropped.append(node.visible_state().drop_loads_of_the_body());\n",
        "                dropped.append(node.visible_state().drop_every_load());\n",
        "edge", "a_write_from_outside_stays_as_an_async_block_gives_nothing",
    ),
    Mutation(
        "G101", "A load handed to an output disposed of meanwhile awaited, so `flush` and `settled` never end (spec §10.5)",
        "crates/lithia/src/engine/graph/visible_state.rs",
        "        if self.is_ghost() {\n            return AwaitedLoads::refused(load, owner);\n",
        "        if self.is_ghost() && false {\n            return AwaitedLoads::refused(load, owner);\n",
        "edge", "an_output_disposed_of_beside_its_hosts_refresh_is_waited_for_by_nothing",
    ),
    Mutation(
        "G102", "A local that a keyed node's load is made of compared by the names its own statement uses alone, so a change "
        "that reaches it through another local starts nothing (spec §4.7)",
        "crates/macro/src/node/load_inputs.rs",
        "            reached.extend(part.used());\n",
        "",
        "edge", "a_local_counts_as_what_it_was_made_from",
    ),
    Mutation(
        "N133", "Two dependencies let through under one name, `|a as c, b as c|`, so the body reads only the last",
        "crates/parsing/src/hosted.rs",
        "            if bound_twice {\n",
        "            if false && bound_twice {\n",
        "macro", "errors_of_outputs_carry_the_specs_messages",
    ),
    Mutation(
        "N134", "The options of an output without parentheses taken for its body, `|x| out { init: 0 } { … }`",
        "crates/parsing/src/hosted.rs",
        "    let has_options: bool = options_then_body_ahead(input);\n",
        "    let has_options: bool = false;\n",
        "forms", "one_output_takes_its_options_without_parentheses",
    ),
    Mutation(
        "G32", "What a load's own code emits to the node it is for taken for a later write of the body, which drops the "
        "load (spec §3.6)",
        "crates/lithia/src/engine/run/emit.rs",
        "            Some(load) if load.output == output => WrittenBy::CodeOfLoad(load),\n",
        "            Some(load) if load.output == output => WrittenBy::Run(run),\n",
        "edge", "what_a_loads_own_code_emits_to_its_node_does_not_drop_it",
    ),
    Mutation(
        "G33", "A load let land staying so once its code has emitted, so one that never ends holds up every later "
        "run's (spec §7.3 item 4)",
        "crates/lithia/src/engine/graph/load.rs",
        "            // It has been let land: from now on it is as any other.\n"
        "            awaited.protected = false;\n",
        "",
        "loom", "a_load_that_emitted_makes_way_for_the_next_runs",
    ),
    Mutation(
        "G34", "A load of a failed node saying only that it waits, so the children the failure failed stay so until it "
        "lands (spec §3.4, §9.2)",
        "crates/lithia/src/engine/protocol/write.rs",
        "ends_with_a_value(self.visible_state()).max(EndedOrBegun::Wait)",
        "EndedOrBegun::Wait",
        "edge", "a_load_of_a_failed_node_ends_its_childrens_failure_at_the_call",
    ),
    Mutation(
        "G35", "A load handed over by another's code never showing `Pending`, as its body has ended (spec §3.7 rule 5)",
        "crates/lithia/src/engine/run/load.rs",
        "                if first {\n",
        "                if first && false {\n",
        "edge", "a_load_handed_over_by_a_loads_code_shows_pending",
    ),
    Mutation(
        "G36", "What a load's code creates held by its node's newest run, though a newer one has started since the run "
        "that handed the load over (spec §10.1)",
        "crates/lithia/src/engine/protocol/reclaim.rs",
        "    !sched.disposed && context::run_of_a_load().is_none_or(is_last)\n",
        "    let _ = is_last;\n"
        "    !sched.disposed\n",
        "edge", "what_a_load_creates_once_a_newer_run_has_started_belongs_to_no_run",
    ),
    Mutation(
        "G37", "A load's first poll no part of the window it was handed over in, so what is there at once reaches its "
        "node's children in a run of their own, and a flush may end before it (spec §3.6, §7.3 item 2)",
        "crates/lithia/src/engine/run/load.rs",
        "        left.append(hold(node, task.load.output, windows));\n",
        "        left.append(hold(node, task.load.output, &ServedPropagationWindows::new()));\n",
        "edge", "a_value_there_at_once_lands_with_the_items_beside_it",
    ),
    Mutation(
        "G38", "The windows that wait for a load's first poll held for good where a write dropped it before (spec §7.3 "
        "item 2)",
        "crates/lithia/src/engine/graph/load.rs",
        "        batch::record_held_windows(self.held);\n",
        "        std::mem::forget(self.held);\n",
        "loom", "a_write_over_a_load_as_it_is_first_polled_lets_go_of_its_readers",
    ),
    Mutation(
        "G39", "The `Pending` of a node shown by its body before the load it awaits was polled, whose value may be there "
        "at once (spec §7.6)",
        "crates/lithia/src/engine/graph/visible_state.rs",
        "        if !awaited.as_deref().is_some_and(AwaitedLoads::first_poll_is_due) {\n",
        "        if !awaited.as_deref().is_some_and(AwaitedLoads::first_poll_is_due) || true {\n",
        "edge", "a_value_there_at_once_shows_no_pending",
    ),
    Mutation(
        "G40", "The items of a later poll delivered in windows other than those its loads are first polled in, so its "
        "children run for each (spec §7.3 item 3)",
        "crates/lithia/src/engine/run/future.rs",
        "if control.first_release_done() { windows } else { Vec::new() };\n",
        "if control.first_release_done() && false { windows } else { Vec::new() };\n",
        "edge", "a_value_there_at_once_lands_with_the_items_beside_it",
    ),
    Mutation(
        "G41", "The children of a node released for a load's first poll as soon as that begins to deliver, so those of "
        "two loads that are there at once run for each (spec §7.3 item 2)",
        "crates/lithia/src/engine/protocol/first_poll.rs",
        "            frame(node.as_node(), &readers, window, &mut work);\n",
        "",
        "loom", "the_readers_of_two_loads_there_at_once_wait_for_both",
    ),
    Mutation(
        "G42", "What the code of a block's load created left to its node when a write drops the load, as the block's run "
        "had ended (spec §8, §10.1)",
        "crates/lithia/src/engine/protocol/write.rs",
        "            protocol::lifecycle::release_creations_of_ended_run(&self.erased(), run);\n",
        "            let _: RunId = run;\n",
        "edge", "a_write_that_drops_a_blocks_load_releases_what_its_code_created",
    ),
    Mutation(
        "G43", "A run that only handed over the load of its node's value taken for one that got under way, so a node "
        "freed while that load is first awaited gives no warning (spec §12)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "    if !node.visible_state().holds_a_load() {\n",
        "    if true {\n",
        "edge", "a_block_dropped_while_its_value_is_first_awaited_warns",
    ),
    Mutation(
        "G44", "An emit landing in an output that was disposed while its host-node's body runs on (spec §3.7, §10.5)",
        "crates/lithia/src/engine/run/emit.rs",
        "        !visible.is_ghost()\n            && match self.by {",
        "        !node.visible_state().is_ghost()\n            && match self.by {",
        "loom", "an_output_is_disposed_as_its_body_emits",
    ),
    Mutation(
        "G45", "A child linked to an output as that is disposed counting on it for support, so it outlives the output "
        "that is left it (spec §10.1, §10.4)",
        "crates/lithia/src/engine/protocol/link.rs",
        "                } else {\n                    crate::engine::lifetime::support::edges::count_parent_edge(\n",
        "                }\n                {\n                    crate::engine::lifetime::support::edges::count_parent_edge(\n",
        "loom", "a_creation_races_the_disposal_of_an_output_it_depends_on",
    ),
    Mutation(
        "G46", "The support an output's edges gave its readers left with them at its disposal (spec §10.4)",
        "crates/lithia/src/engine/lifetime/support/edges.rs",
        "    add(&reader.support_edges, -supporting);\n",
        "    add(&reader.support_edges, supporting - supporting);\n",
        "edge", "an_effect_left_with_a_live_output_is_supported_through_it",
    ),
    Mutation(
        "G47", "An output's disposal taking edges back from under a trial that walked them, which then finds a node "
        "outside its loop unsupported (spec §10.1)",
        "crates/lithia/src/engine/lifetime/dispose.rs",
        "    sched.lose_edges();\n",
        "",
        "lib", "disposing_an_output_tells_the_trial_that_claimed_its_host_node",
    ),
    Mutation(
        "G48", "A reflow of an output rerunning its host-node's body and every output's readers (spec §3.7, §7.6)",
        "crates/lithia/src/api/free.rs",
        "    let output: Option<SubNode> = handle.output_index.map(SubNode::part_at);\n",
        "    let output: Option<SubNode> = handle.output_index.map(SubNode::part_at).filter(|_: &SubNode| false);\n",
        "edge", "a_reflow_of_an_output_reruns_its_readers_alone",
    ),
    Mutation(
        "G49", "A node linked to a scoped output nobody holds without counting that the output holds it back, so support "
        "reaches it (spec §10.2)",
        "crates/lithia/src/engine/lifetime/support/edges.rs",
        "    add(&child.blocking_parents, blocking);\n",
        "    add(&child.blocking_parents, blocking.min(i64::from(flags_of(parent.lifetime()) & BLOCKS != 0)));\n",
        "loom", "a_scoped_output_is_let_go_of_as_a_body_makes_a_memo_on_it",
    ),
    Mutation(
        "G50", "An output scoped after its last outside handle dropped, and nobody then settling what depends on it "
        "(spec §10.2)",
        "crates/lithia/src/engine/lifetime/support/edges.rs",
        "            settle_output(&handle.node, index);\n        }\n    }\n}\n",
        "        }\n    }\n}\n",
        "loom", "an_output_is_scoped_as_its_last_handle_drops",
    ),
    Mutation(
        "G51", "A disposed output nobody held leaving its readers held back, so its host-node's other outputs don't "
        "support them (spec §10.2, §10.4)",
        "crates/lithia/src/engine/lifetime/support/edges.rs",
        "    add(&reader.blocking_parents, -blocking);\n",
        "    add(&reader.blocking_parents, blocking - blocking);\n",
        "edge", "disposing_a_scoped_output_nobody_holds_lets_the_other_support_its_reader",
    ),
    Mutation(
        "G52", "The handles a finished `move` block handed out not counted as its scoped output's (spec §10.2)",
        "crates/lithia/src/engine/lifetime/handles.rs",
        "                add_outside(&held.handle, held.count);\n",
        "                support::rise::add_anchors(held.handle.node.lifetime(), held.count, || held.handle.node.clone());\n",
        "edge", "a_handle_moved_out_of_a_finished_move_block_holds_a_scoped_output",
    ),
    Mutation(
        "O7", "An emit landing in whatever body is polled, not refused where another body, or a later run, carried it "
        "off (spec §3.6)",
        "crates/lithia/src/engine/run/emit.rs",
        "        self.node == other.node && self.run == other.run\n",
        "        self.node == other.node || self.run == other.run || true\n",
        "edge", "an_emit_carried_into_another_body_is_refused_and_changes_neither_node",
    ),
    Mutation(
        "O12", "An emit taken for its node's current run though a run before it carried it off (spec §3.6)",
        "crates/lithia/src/engine/run/emit.rs",
        "        self.node == other.node && self.run == other.run\n",
        "        self.node == other.node && (self.run == other.run || true)\n",
        "edge", "an_emit_carried_out_of_its_run_is_refused_wherever_it_is_called",
    ),
    Mutation(
        "O8", "The value a body that emits `node` ends with not taken as the node's written type, so it does not coerce "
        "to it (spec §3.6, §3.7)",
        "crates/macro/src/node/derived.rs",
        "        syn::ReturnType::Default => typed_value_of(host, body.emits.node, &body.written),\n",
        "        syn::ReturnType::Default => None,\n",
        "macro", "expansions_match_their_snapshots",
    ),
    Mutation(
        "O9", "The failure of a load an output awaits taken for its body's, so it fails every output (spec §3.7 rule 5)",
        "crates/lithia/src/engine/run/emit.rs",
        "        // The node's own value waits for the item of a later run",
        "        if failure.is_some() {\n"
        "            node.body_failed(failure?);\n"
        "            return Some(EffectOnState { state, dropped: DroppedLoads::default(), next: None });\n"
        "        }\n"
        "        // The node's own value waits for the item of a later run",
        "edge", "a_value_that_fails_to_arrive_fails_its_output_alone",
    ),
    Mutation(
        "O10", "A change waking its streams under the lock of their sender, which a waker that makes a stream or "
        "writes then takes again (spec §11.4 step 1)",
        "crates/lithia/src/engine/graph/node.rs",
        "    let sender: Option<ChangeSender> = slot.lock().clone();\n    if let Some(sender) = sender {\n",
        "    if let Some(sender) = slot.lock().as_ref() {\n",
        "lib", "wakes",
    ),
    Mutation(
        "V1", "A word cell's write leaving its count even, so a reader takes the word before its stamp",
        "crates/lithia/src/engine/sync.rs",
        "                        before | WRITING,\n",
        "                        before,\n",
        "loom", "a_word_is_read_only_once_its_stamp_is_taken",
    ),
    Mutation(
        "V2", "A word cell's reader without its acquire fence, so its second count may be stale",
        "crates/lithia/src/engine/sync.rs",
        "                fence(std::sync::atomic::Ordering::Acquire);\n",
        "\n",
        "loom", "a_word_is_read_only_once_its_stamp_is_taken",
    ),
    Mutation(
        "V3", "A word cell's writer without its release fence, so its word may land before its odd count",
        "crates/lithia/src/engine/sync.rs",
        "                fence(std::sync::atomic::Ordering::Release);\n",
        "\n",
        "loom", "a_word_is_read_only_once_its_stamp_is_taken",
    ),
    Mutation(
        "I1", "An output's id its host-node's, so two outputs of one host-node and the host-node share one",
        "crates/lithia/src/engine/graph/place.rs",
        "            ValueLocation::Output(_, cell) => cell.id,\n",
        "            ValueLocation::Output(host, _) => host.identity().id,\n",
        "edge", "each_output_has_an_id_of_its_own_and_a_sub_graph_its_host_nodes",
    ),
    Mutation(
        "I2", "A keyed change detector comparing an output's handle by its host-node, so a capture of another output of it "
        "reclaims the node unchanged", "crates/lithia/src/api/handle/mod.rs",
        "            fn __lithia_node_id(&self) -> NodeId {\n                self.place().id()\n",
        "            fn __lithia_node_id(&self) -> NodeId {\n                self.place().as_node().identity().id\n",
        "edge", "a_swapped_output_of_one_host_node_reruns_the_same_node",
    ),
    Mutation(
        "I3", "A `Ref` built from a primitive holding it in an `Arc`, so it is never `ptr_eq` to a read of it",
        "crates/lithia/src/api/handle/reference.rs",
        "        if is_word::<K>() { Ref::word(Word::of::<K>(to_bits(&value))) } else { Ref::new(Arc::new(value)) }\n",
        "        if false { Ref::word(Word::of::<K>(to_bits(&value))) } else { Ref::new(Arc::new(value)) }\n",
        "lib", "built_from_a_value_or_an_arc_it_is_held_as_a_read_holds_it",
    ),
    Mutation(
        "I4", "Sites compared by their `function` pointer too, so one call's site may differ from itself",
        "crates/lithia/src/api/site.rs",
        "        (self.file, self.line, self.column, self.name, self.path)\n"
        "            == (other.file, other.line, other.column, other.name, other.path)\n",
        "        (self.file, self.line, self.column, self.name, self.path, self.function as usize)\n"
        "            == (other.file, other.line, other.column, other.name, other.path, other.function as usize)\n",
        "lib", "sites_are_equal_where_their_calls_are_whatever_their_function_and_count",
    ),
    Mutation(
        "I5", "A stream never saying it has ended, so `select!` polls it past its `None`",
        "crates/lithia/src/api/handle/changes.rs",
        "    fn is_terminated(&self) -> bool {\n        self.inner.is_none()\n",
        "    fn is_terminated(&self) -> bool {\n        false\n",
        "edge", "a_stream_is_terminated_once_it_has_ended",
    ),
    Mutation(
        "I6", "An operator between two `Ref`s taking its operands the other way round",
        "crates/lithia/src/api/handle/reference.rs",
        "                (&*self).$method(&*other)\n",
        "                (&*other).$method(&*self)\n",
        "edge", "a_read_computes_iterates_and_converts_as_its_value",
    ),
    Mutation(
        "P30", "A run that goes on as its node's parents fail no last run once they recover, so the body runs again on what it "
        "has read (spec §9.2)",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "(runs.run_in_flight.is_some() || !node.failed_by_itself())",
        "runs.run_in_flight.is_none() && !node.failed_by_itself()",
        "edge", "a_parent_that_recovers_as_the_body_runs_leaves_the_node_to_that_run_or_a_newer_one",
    ),
    Mutation(
        "P31", "A reflow or a forced rerun that a parent's failure prevents leaving its node's last run, so the node is "
        "restored without it (spec §7.2, §9.2)",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "                if outlasting {\n                    runs.ran_at = Stamp::NONE;\n",
        "                if false && outlasting {\n                    runs.ran_at = Stamp::NONE;\n",
        "validation", "a_node_reflowed_while_its_parent_is_failed_reruns_once_it_recovers",
    ),
    Mutation(
        "P32", "A run start a parent's failure prevents leaving the node's last run though it took a reflow or a forced "
        "rerun (spec §7.2, §9.2)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "                if protected || outlasting {\n",
        "                if protected || (false && outlasting) {\n",
        "lib", "a_start_its_parents_failure_prevents",
    ),
    Mutation(
        "P33", "A node its own panic had failed keeping its last run as its parents recover, so it is restored without the inputs "
        "it panicked on (spec §9.2)",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "(runs.run_in_flight.is_some() || !node.failed_by_itself())",
        "{\n        let _ = node;\n        true\n    }",
        "validation", "had_panicked",
    ),
    Mutation(
        "P34", "A cut rerun not carrying on the reflow or forced rerun its refused entry was due for, so a keyed refresh "
        "that was cut is lost to a parent's failure (spec §7.4, §9.2)",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "            reasons_outlasting_a_failure: entry.reasons_outlasting_a_failure(),\n",
        "            reasons_outlasting_a_failure: RunReason::empty(),\n",
        "validation", "a_cut_keyed_refresh",
    ),
    Mutation(
        "P35", "A cut rerun counting as a forced one, so a write cycle through a failure runs its writer again, which "
        "writes again (spec §7 rule 6, §9.2)",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "Seed::CutRerun(carried) => entry.due.insert(RunReason::CUT_RERUN | carried),\n",
        "Seed::CutRerun(carried) => entry.due.insert(RunReason::FORCE | carried),\n",
        "validation", "a_write_cycle_through_a_failure",
    ),
    Mutation(
        "P36", "A start its parents' failure prevents keeping the node's last run though it was to take over a superseded "
        "run, so the node is restored `Ready` with the value from before what that run was for (spec §9.2)",
        "crates/lithia/src/engine/protocol/lifecycle.rs",
        "                if protected || outlasting {\n",
        "                if (false && protected) || outlasting {\n",
        "validation", "cut_rerun_from_taking_over",
    ),
    Mutation(
        "P37", "A value the node is given while its parents fail it ending that failure (spec §9.2)",
        "crates/lithia/src/engine/graph/visible_state.rs",
        "            return DroppedLoads::default();\n        }\n        let mut awaited: MutexGuard<'_, AwaitedLoadsSlot> = "
        "self.awaited.lock();\n        self.succeed(",
        "            return DroppedLoads::default();\n        }\n        self.inherit_no_more();\n"
        "        let mut awaited: MutexGuard<'_, AwaitedLoadsSlot> = self.awaited.lock();\n        self.succeed(",
        "edge", "a_body_goes_on_as_its_nodes_parent_fails_and_its_value_stands_once_that_recovers",
    ),
    Mutation(
        "P38", "A node whose parents fail it showing the failure of its own (spec §9.2)",
        "crates/lithia/src/engine/graph/visible_state.rs",
        "        if let Some(inherited) = self.inherited_failure() {\n            return Some(match",
        "        if let Some(inherited) = None::<Arc<Failure>> {\n            return Some(match",
        "edge", "a_body_that_panics_after_its_nodes_parent_failed_runs_again_once_that_recovers",
    ),
    Mutation(
        "P39", "A write from outside to an output ending the failure its host-node brings it, which an emit leaves (spec §3.7 "
        "rule 4)",
        "crates/lithia/src/engine/protocol/write.rs",
        "                displaced.dropped_loads.append(cell.visible_state.value_is_there());\n",
        "                displaced.dropped_loads.append(cell.visible_state.value_is_there());\n"
        "                cell.visible_state.inherit_no_more();\n",
        "edge", "a_write_to_an_output_ends_no_failure_of_its_host_node_whoever_makes_it",
    ),
    Mutation(
        "P40", "An error through the parents leaving out what the node failed with itself (spec §9.2)",
        "crates/lithia/src/engine/graph/visible_state.rs",
        "                    both.causes.push(own);\n",
        "                    drop(own);\n",
        "edge", "an_error_through_the_parents_names_the_nodes_own_failure_too",
    ),
    Mutation(
        "P41", "A failed node `Ready` with an earlier load's value while a later one is to come (spec §9.1)",
        "crates/lithia/src/engine/graph/visible_state.rs",
        "                if a_later_load {\n",
        "                if false {\n",
        "edge", "a_failed_node_is_pending_once_a_load_gives_it_a_value_while_a_later_one_is_to_come",
    ),
    Mutation(
        "P42", "The end of an inherited failure showing a `Pending` before the first poll of the load awaited (spec §7.6)",
        "crates/lithia/src/engine/graph/visible_state.rs",
        "if unpolled { phase::STABILIZED_PENDING } else { 0 }",
        "if unpolled { 0 } else { 0 }",
        "edge", "a_node_restored_before_its_loads_first_poll_has_ended_shows_no_pending",
    ),
    Mutation(
        "P43", "A node whose parents recovered failed on until the run that goes on ends, where the rerun it is due for "
        "waits for that (spec §7.2, §9.2)",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "            if !force || runs.run_in_flight.is_some() {\n",
        "            if !force {\n",
        "edge", "a_node_whose_run_is_not_superseded_fails_no_more_once_its_parents_recover",
    ),
    Mutation(
        "P44", "A reflow of a node its parents fail leaving it no last run though one goes on, which their recovery then "
        "supersedes (spec §7.2, §9.2)",
        "crates/lithia/src/engine/protocol/propagate.rs",
        "            if !for_a_reflow || runs.run_in_flight.is_none() {\n",
        "            if true || !for_a_reflow {\n",
        "edge", "a_reflow_of_a_failed_node_waits_for_the_run_under_way",
    ),
    Mutation(
        "P45", "A run of a node without a value yet that starts as its parents recover showing a `Pending` before its "
        "first poll ended (spec §7.6)",
        "crates/lithia/src/engine/graph/visible_state.rs",
        "            self.clear_bits(phase::STABILIZED_PENDING);\n            self.inherit_no_more();\n",
        "            self.inherit_no_more();\n",
        "edge", "a_node_that_never_ran_stays_failed_while_its_first_run_is_in_its_first_poll",
    ),
    Mutation(
        "P29", "A release dropping the change of a sub-node its reader's last run started after, so the reader settles "
        "beside that run and a join runs on its old value (spec §7.2, §7.6)",
        "crates/lithia/src/engine/graph/sub_nodes.rs",
        "    if changed < carry && changed <= since && changed <= ran_at {",
        "    let _ = since;\n    if changed < carry && changed <= ran_at {",
        "edge", "a_join_waits_for_a_run_in_flight_that_read_an_emit_before_its_poll_ended",
    ),
    Mutation(
        "P28", "An output's readers taking its host-node's version for the output's own stamp, so they rerun "
        "for any output's change, as outputs past the sixtieth once did (spec §3.7 rule 6, §7.6)",
        "crates/lithia/src/engine/graph/node.rs",
        "                    cell.visible_state().version.load(Ordering::Acquire)\n",
        "                    self.visible_state().version.load(Ordering::Acquire).max(\n"
        "                        cell.visible_state().version.load(Ordering::Acquire),\n"
        "                    )\n",
        "edge", "a_reader_of_one_output_of_a_derived_host_node_runs_for_its_changes_alone",
    ),
    Mutation(
        "I7", "A keyed lookup comparing parents alone, not what the creation reads of each, so a node reading one output "
        "of a host-node is refreshed to read another and never reruns on it",
        "crates/lithia/src/engine/protocol/reclaim.rs",
        "            && *candidate.edges() == *edges\n",
        "            && candidate.edges().iter().map(|edge: &Edge| edge.parent)\n"
        "                .eq(edges.iter().map(|edge: &Edge| edge.parent))\n",
        "edge", "a_dependency_moved_to_another_output_of_one_host_node_makes_a_new_node",
    ),
    Mutation(
        "A1", "A reader counted as it is taken, so `node.state().get()` anchors its node and lets it go for nothing "
        "(spec §3.4)", "crates/lithia/src/api/handle/readers.rs",
        "                $ty { watch: PartReader::lazy(handle, $part), stream: None }\n",
        "                $ty { watch: PartReader::new(&handle, $part), stream: None }\n",
        "lib", "a_reader_read_at_once_counts_nothing_and_one_kept_counts_as_an_outside_handle",
    ),
    Mutation(
        "A2", "A reader polled without counting, so a stream kept past its node's handles anchors nothing (spec §3.4)",
        "crates/lithia/src/api/handle/readers.rs",
        "                let this: &mut $ty = self.get_mut();\n                this.watch.keep();\n",
        "                let this: &mut $ty = self.get_mut();\n",
        "lib", "a_reader_read_at_once_counts_nothing_and_one_kept_counts_as_an_outside_handle",
    ),
    Mutation(
        "A3", "The trace of a run's writes pruned at every write, so a run writing many nodes is quadratic (spec §11.3)",
        "crates/lithia/src/testing/trace.rs",
        "    if lists.wrote.len() >= 2 * lists.wrote_floor.max(8) {\n",
        "    if !lists.wrote.is_empty() {\n",
        "lib-util", "a_run_writing_many_nodes_looks_at_each_a_few_times",
    ),
    Mutation(
        "T1", "`#[lithia::main]`'s body run as a plain future, so the entry task's writes are batched one by one",
        "crates/macro/src/attrs.rs",
        "        Entry::Main => quote_spanned!(span=> #lithia::__private::entry(async move #body).await),\n",
        "        Entry::Main => quote_spanned!(span=> (async move #body).await),\n",
        "validation", "case_ck_main_batches_on_the_runtime_tokio_starts",
    ),
    Mutation(
        "T2", "`#[lithia::test]`'s body run as a plain future, so the entry task's writes are batched one by one",
        "crates/macro/src/attrs.rs",
        "            quote_spanned!(span=> #lithia::__private::entry_test(#name, async move #body).await)\n",
        "            quote_spanned!(span=> { let _ = #name; (async move #body).await })\n",
        "validation", "case_ck_batches_on_a_multi_threaded_runtime",
    ),
    Mutation(
        "T3", "A bare attribute's tokio named by the crate's own `tokio`, which a crate need not have",
        "crates/macro/src/attrs.rs",
        "        Entry::Main => syn::parse_quote!(#lithia::__private::tokio::main(crate = #tokio)),\n",
        "        Entry::Main => syn::parse_quote!(#lithia::__private::tokio::main),\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "T4", "tokio's attribute below lithia's missed, so both start a runtime",
        "crates/macro/src/attrs.rs",
        "        && segments.iter().any(|segment: &String| segment == \"tokio\")\n",
        "        && segments.iter().all(|segment: &String| segment == \"tokio\")\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "T5", "tokio's attribute above lithia's reported as a missing `async`",
        "crates/macro/src/attrs.rs",
        "    found == (true, true)\n",
        "    found == (true, false)\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "T6", "Arguments written as lithia's own taken for no attribute, so the error does not spell tokio's",
        "crates/macro/src/attrs.rs",
        "    if metas.iter().all(is_argument) {\n",
        "    if metas.len() > 9 && metas.iter().all(is_argument) {\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "T7", "A bare `#[lithia::test]` on tokio's current-thread default, so lithia's tests no longer run threaded",
        "crates/macro/src/attrs.rs",
        "syn::parse_quote!(#lithia::__private::tokio::test(crate = #tokio, flavor = \"multi_thread\")),\n",
        "syn::parse_quote!(#lithia::__private::tokio::test(crate = #tokio)),\n",
        "validation", "case_ck_a_bare_test_runs_threaded",
    ),
    Mutation(
        "N84", "Any macro whose path ends in `node` taken for lithia's `node!`, so `x: other::node!(…)` is laid out "
        "as a sub-graph", "crates/parsing/src/macros.rs",
        "    macro_of(path) == Some(\"node\")\n",
        "    path.segments.last().is_some_and(|last: &syn::PathSegment| last.ident == \"node\")\n",
        "forms", "only_lithias_node_makes_a_field_a_sub_graph",
    ),
    Mutation(
        "N85", "Macros in a body's last loop not read, so a `select!` arm's `break v` is forced to `()`",
        "crates/parsing/src/syntax/exits.rs",
        "    fn visit_macro(&mut self, mac: &'ast syn::Macro) {\n",
        "    fn visit_macro(&mut self, mac: &'ast syn::Macro) {\n        if self.leaving != ExitTarget::Early {\n"
        "            return;\n        }\n",
        "parsing", "a_body_never_completes_only_where_nothing_can_leave_its_loop",
    ),
    Mutation(
        "N86", "A `select!` not read arm by arm, so one whose arms only `continue` is taken as leaving its loop",
        "crates/parsing/src/syntax/exits.rs",
        "        \"select\" => {\n",
        "        \"select\" if false => {\n",
        "parsing", "a_body_never_completes_only_where_nothing_can_leave_its_loop",
    ),
    Mutation(
        "N87", "A hidden option a user writes taken as an expansion's, so code can set a node's name and node path",
        "crates/parsing/src/input.rs",
        "    HIDDEN_OPTIONS.contains(&name.as_str()) && ident.span().source_text().as_deref() != Some(name.as_str())\n",
        "    HIDDEN_OPTIONS.contains(&name.as_str())\n",
        "forms", "hidden_options_pass_only_where_an_expansion_wrote_them",
    ),
    Mutation(
        "N88", "Each `node!` reads and hashes its whole file again, so naming a file's sites costs the square of their "
        "number", "crates/parsing/src/site/cache.rs",
        "        && (entry.len, entry.modified, entry.racy) == (len, modified, false)\n",
        "        && false\n",
        "cost", "naming_each_site_reads_its_file_once_while_it_stays",
    ),
    Mutation(
        "N89", "A name resolved by looking at every scope of its file, so reading a file costs the square of its names",
        "crates/parsing/src/site/bindings.rs",
        "        let started: usize = self.by_start.partition_point(|index: &usize| self.scopes[*index].start <= at);\n"
        "        let mut chain: Vec<usize> = Vec::new();\n",
        "        let mut chain: Vec<usize> = (0..self.scopes.len())\n"
        "            .filter(|index: &usize| {\n                looked(1);\n"
        "                self.scopes[*index].start <= at && at < self.scopes[*index].end\n            })\n"
        "            .collect();\n"
        "        chain.sort_by(|a: &usize, b: &usize| {\n"
        "            let (outer, inner): (&Scope, &Scope) = (&self.scopes[*a], &self.scopes[*b]);\n"
        "            inner.start.cmp(&outer.start).then(outer.end.cmp(&inner.end)).then(b.cmp(a))\n        });\n"
        "        let started: usize = 0;\n",
        "cost", "reading_a_file_resolves_each_name_in_steps_that_do_not_grow_with_the_file",
    ),
    Mutation(
        "N90", "A name's bindings found among every binding of its file, so reading a file costs the square of its names",
        "crates/parsing/src/site/bindings.rs",
        "                .map_or(&[], Vec::as_slice);\n            looked(1);\n",
        "                .map_or(&[], Vec::as_slice);\n"
        "            let all: Vec<usize> = (0..self.bindings.len())\n"
        "                .filter(|binding: &usize| {\n                    looked(1);\n"
        "                    self.bindings[*binding].scope == index && self.bindings[*binding].name == name\n"
        "                })\n                .collect();\n"
        "            let bound: &[usize] = if all.len() == bound.len() { &all } else { bound };\n",
        "cost", "reading_a_file_resolves_each_name_in_steps_that_do_not_grow_with_the_file",
    ),
    Mutation(
        "N91", "A doctest wrapped in `fn main` only where its text lacks `fn main`, so `fn main_helper` leaves it unwrapped",
        "crates/parsing/src/site/doctest.rs",
        "        let wrapped: usize = usize::from(!super::walk::has_main(&text));\n",
        "        let wrapped: usize = usize::from(!text.contains(\"fn main\"));\n",
        "parsing", "a_doctest_is_wrapped_unless_it_parses_with_a_main_and_its_block_ends_at_a_fence_as_long",
    ),
    Mutation(
        "N92", "An included file's includer looked for in the package's tests, examples and benches too",
        "crates/parsing/src/site/include.rs",
        "                || (root && OTHER_TARGETS.contains(&name.as_str()))\n",
        "                || (root && OTHER_TARGETS.contains(&name.as_str()) && false)\n",
        "parsing", "an_included_files_includer_is_its_packages_own_module_and_one_without_types_is_named",
    ),
    Mutation(
        "N93", "A type named by a keyword spelled as the keyword, which the macro cannot write", "crates/parsing/src/names.rs",
        "        Err(_) => Ident::new_raw(name, span),\n",
        "        Err(_) => Ident::new(name, span),\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "N94", "syn's reason for a file it cannot read dropped, so `types!()` says only that it could not parse it",
        "crates/parsing/src/site/walk.rs",
        "        NotFound::Unparsed { message: error.to_string(), at: position(error.span()) }\n",
        "        NotFound::Unparsed { message: String::new(), at: position(error.span()) }\n",
        "parsing", "a_file_syn_cannot_read_says_what_and_where",
    ),
    Mutation(
        "N95", "No node path taken for the fallback's, so code keying state by paths cannot refuse a positional one",
        "crates/lithia/src/api/site.rs",
        ".and_then(|rest: &str| rest.strip_prefix(\"@L\"))",
        ".and_then(|rest: &str| rest.strip_prefix(\"L\"))",
        "lib", "only_the_fallbacks_node_path_is_positional",
    ),
    Mutation(
        "N96", "The glob that brings a module's named types in always `pub`, whatever visibility `types!(…)` gives",
        "crates/macro/src/types/mod.rs",
        "        #vis use self::#module::*;\n",
        "        pub use self::#module::*;\n",
        "macro", "a_visibility_given_goes_on_every_type_trait_module_and_re_export_as_spelled_where_each_stands",
    ),
    Mutation(
        "N97", "A named type's read-only view holding a derived sub-node as its `DerivedHandle`, which disposes, "
        "reflows and scopes it", "crates/macro/src/types/define.rs",
        "        (ViewKind::Own, Role::Derived) => quote!(#lithia::DerivedHandle<#value>),\n",
        "        (ViewKind::Own | ViewKind::Accessor, Role::Derived) => quote!(#lithia::DerivedHandle<#value>),\n",
        "macro", "every_view_holds_each_sub_node_as_its_role_takes_it_there",
    ),
    Mutation(
        "N98", "A named type's views of handles deref to their nodes mutably, so an assignment or swap parts a sub-node "
        "from its host", "crates/lithia/src/expand/views.rs",
        "            fn deref(&self) -> &$($nodes)::+ {\n                &self.__lithia_nodes\n            }\n        }\n",
        "            fn deref(&self) -> &$($nodes)::+ {\n                &self.__lithia_nodes\n            }\n        }\n"
        "        impl ::core::ops::DerefMut for $this {\n"
        "            fn deref_mut(&mut self) -> &mut $($nodes)::+ {\n                &mut self.__lithia_nodes\n"
        "            }\n        }\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "N99", "A named type's `set_values()` writing each sub-node in a batch of its own outside a lithia task",
        "crates/lithia/src/expand/named.rs",
        "    if context::with_frame(|frame: Option<&Frame>| frame.is_some()) {\n",
        "    if true {\n",
        "lib", "one_batch_collects_the_writes_made_outside_a_task_into_one_batch",
    ),
    Mutation(
        "N100", "An unnamed sub-graph's `Debug` showing its host-node alone, none of its subtles' ids",
        "crates/lithia/src/api/sub_graph/mod.rs",
        "        self.subs.__lithia_ids(&mut |name: &'static str, id: NodeId| {\n",
        "        let _ = &self.subs;\n        (|_: &mut dyn FnMut(&'static str, NodeId)| {})(&mut |name: &'static str, id: NodeId| {\n",
        "named", "a_sub_graphs_debug_shows_its_name_and_its_nodes_ids_and_no_value",
    ),
    Mutation(
        "N101", "What a crate names for each dependency ignored, so a keyed node told to read another part is reclaimed "
        "unchanged when its captures are equal",
        "crates/lithia/src/engine/graph/keyed.rs",
        "            Some(lists) if !lists[at].is_empty() => {\n",
        "            Some(lists) if false && !lists[at].is_empty() => {\n",
        "edge", "a_keyed_node_with_equal_captures_a_crate_gives_other_masks_is_made_anew",
    ),
    Mutation(
        "N120", "A duplicate key reported by the lookup and again as the fresh node joins its creator",
        "crates/lithia/src/engine/protocol/reclaim.rs",
        "        if duplicate && found.is_some() {\n",
        "        if duplicate {\n",
        "edge", "a_run_that_makes_two_nodes_with_one_key_at_one_site_is_warned_once",
    ),
    Mutation(
        "T8", "A test's timer thread sleeping out its whole limit, one sleeping thread kept per test that ended",
        "crates/lithia/src/expand/entry.rs",
        "            if ended.recv_timeout(limit) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {\n",
        "            std::thread::sleep(limit);\n            if ended.try_recv() == Err(std::sync::mpsc::TryRecvError::Empty) {\n",
        "lib", "a_tests_timer_thread_ends_with_the_test_not_with_its_limit",
    ),
    Mutation(
        "N102", "`Identified` left unsealed, so another crate implements it for a type of its own",
        "crates/lithia/src/api/handle/mod.rs",
        "pub trait Identified: sealed::Sealed {\n",
        "pub trait Identified {\n",
        "compile", "compile_errors",
    ),
    Mutation(
        "N103", "An `.await` in a derived body not seen, so a body that awaits is taken for a synchronous one",
        "crates/parsing/src/syntax/awaits.rs",
        "        self.found(node.await_token.span);\n        syn::visit::visit_expr_await(self, node);\n",
        "        syn::visit::visit_expr_await(self, node);\n",
        "parsing", "a_body_awaits_where_it_awaits_itself",
    ),
    Mutation(
        "N104", "An `.await` inside a nested closure taken for the body's, so the body is made async for it",
        "crates/parsing/src/syntax/awaits.rs",
        "        syn::visit::visit_expr_await(self, node);\n    }\n\n"
        "    fn visit_expr_closure(&mut self, _: &'ast ExprClosure) {}\n",
        "        syn::visit::visit_expr_await(self, node);\n    }\n\n",
        "parsing", "a_body_awaits_where_it_awaits_itself",
    ),
    Mutation(
        "N105", "`select!` and `join!` not taken to await, so a body around one is left synchronous",
        "crates/parsing/src/syntax/awaits.rs",
        "        if AWAITING_MACROS.contains(&macro_name(&mac.path).as_str()) && !blocking {\n",
        "        if macro_name(&mac.path).is_empty() && !blocking {\n",
        "parsing", "a_body_awaits_where_it_awaits_itself",
    ),
    Mutation(
        "N106", "A body that is an async block not taken for an async body, so its future borrows the run's captures",
        "crates/macro/src/node/derived.rs",
        "    if let Expr::Async(block) = ungroup_all(&closure.body) {\n",
        "    if false && let Expr::Async(block) = ungroup_all(&closure.body) {\n",
        "macro", "expansions_match_their_snapshots",
    ),
    Mutation(
        "N107", "A body in parentheses probed for a future, so a future it returns is awaited, not kept",
        "crates/macro/src/node/derived.rs",
        "    let parenthesized: bool = matches!(ungroup_all(&written), Expr::Paren(_));\n",
        "    let parenthesized: bool = false;\n",
        "macro", "expansions_match_their_snapshots",
    ),
    Mutation(
        "N108", "A body nothing marks async created as a synchronous one, so the future it returns is its value",
        "crates/macro/src/node/derived.rs",
        "        (false, true) => returned_kind(holds.is_some() || host.is_some()),",
        "        (false, true) => quote!(#lithia::__private::ReturnsValue),",
        "macro", "expansions_match_their_snapshots",
    ),
    Mutation(
        "N110", "An output's first value taken for a change where `equals` finds what it held before the same, unlike a "
        "derived node's (spec §3.7 rule 5, §6.4)",
        "crates/lithia/src/engine/graph/outputs.rs",
        "        let Some(current) = current else { return true };\n        // A copy",
        "        let Some(current) = current else { return true };\n"
        "        if self.visible_state.phase() & crate::engine::graph::visible_state::phase::AWAITS_FIRST_VALUE != 0 {\n"
        "            return true;\n        }\n        // A copy",
        "edge", "a_first_value_equal_to_the_one_there_ends_the_wait_and_is_no_change",
    ),
    Mutation(
        "N111", "A name in the invisible group of a `macro_rules!` expression not seen, so reading it counts as a "
        "write (spec §4.2)", "crates/macro/src/captures/mod.rs",
        "        match ungroup_all(expr) {\n            Expr::Path(path) => single_name(path),",
        "        match expr {\n            Expr::Path(path) => single_name(path),",
        "macro", "reads_through_the_group_a_macro_rules_expression_arrives_in",
    ),
    Mutation(
        "N112", "A `let` in an expression macro's arguments bound for the code after it, so a name it shares is no "
        "longer captured (spec §4.2)", "crates/macro/src/captures/mod.rs",
        "        self.in_unknown_statement = outside;\n        if !statement {\n            self.pop();\n",
        "        self.in_unknown_statement = outside;\n        if !statement {\n"
        "            let bound: Bindings = self.scopes.pop().unwrap_or_default();\n"
        "            self.scopes.last_mut().into_iter().for_each(|scope: &mut Bindings| scope.extend(bound.clone()));\n",
        "macro", "a_let_in_a_macros_arguments_binds_inside_them_alone",
    ),
    Mutation(
        "N113", "A keyword before a call's path read as its first segment, so `return ::lithia::node!(…)` in a macro "
        "no parser reads is no site (spec §4.3)", "crates/parsing/src/macros.rs",
        "        let segment: &TokenTree = trees.get(next).filter(|tree: &&TokenTree| segment_ident(tree))?;\n",
        "        let segment: &TokenTree = trees.get(next).filter(|tree: &&TokenTree| matches!(tree, TokenTree::Ident(_)))?;\n",
        "parsing", "a_keyword_before_a_calls_path_is_no_part_of_it",
    ),
    Mutation(
        "N114", "`{self}` not renamed in the first string of a macro lithia does not know, which the captures are "
        "read from (spec §4.2)", "crates/macro/src/captures/mod.rs",
        "                ArgumentReading::Code { format_string_at }\n",
        "                ArgumentReading::Code { format_string_at: format_string_at.filter(|_: &usize| false) }\n",
        "macro", "rewriting_self_renames_each_string_the_captures_are_read_from",
    ),
    Mutation(
        "N115", "An output's option written `name = value` refused with syn's \"expected `,`\" (spec §4.6)",
        "crates/parsing/src/hosted.rs",
        "            refuse_assigned(input, &name)?;\n",
        "",
        "forms", "parsing_refuses_what_no_form_can_hold",
    ),
    Mutation(
        "N116", "A keyword-named module of nested types shown without its `r#` in `types!()`'s refusals (spec §4.3)",
        "crates/macro/src/types/refusals.rs",
        "            let shown: String = nested_in(path, nested);\n",
        "            let shown: String = nested_in(path, nested).replace(\"r#\", \"\");\n",
        "macro", "a_type_nested_under_a_keyword_named_module_is_spelled_with_it_raw",
    ),
    Mutation(
        "N117", "A format string placed by the argument it is among, so a comma in a turbofish before it shifts which "
        "literal is renamed (spec §4.2)", "crates/macro/src/captures/mod.rs",
        "        argument_starts(tokens).get(argument).copied()\n",
        "        argument_starts(tokens).get(argument).map(|_: &usize| 2 * argument)\n",
        "macro", "rewriting_self_renames_the_format_string_past_a_turbofishs_comma",
    ),
    Mutation(
        "N118", "A width or precision that names `self` captured but not renamed (spec §4.2)",
        "crates/macro/src/captures/self_.rs",
        "|at: &Range<usize>| &text[at.clone()] == \"self\"",
        "|at: &Range<usize>| &text[at.clone()] == \"self\" && !text[at.end..].starts_with('$')",
        "macro", "rewriting_self_renames_every_inline_name_the_captures_read",
    ),
    Mutation(
        "N119", "`crate`, `self` and `super` taken for no segment of a macro's path, so `crate::lithia::node!` is "
        "read as lithia's (spec §4.3)", "crates/macro/src/captures/self_.rs",
        "        let segment: bool = start >= 3 && segment_ident(&trees[start - 3]);\n",
        "        let segment: bool = start >= 3 && syn::parse2::<Ident>(trees[start - 3].clone().into()).is_ok();\n",
        "macro", "rewriting_self_reads_a_macros_whole_path",
    ),
    Mutation(
        "N121", "A function called through a `macro_rules!` expression captured as a value it may write (spec §4.2)",
        "crates/macro/src/captures/mod.rs",
        "                match ungroup_all(&call.func) {\n",
        "                match &*call.func {\n",
        "macro", "a_function_called_through_a_macro_rules_expression_is_no_capture",
    ),
    Mutation(
        "N122", "A macro's statements that start with a `let` read as expressions, so `let ok = a.get() && b.get()` "
        "reads neither (spec §3.1)", "crates/parsing/src/macros.rs",
        "            && let Some(MacroArguments::Statements(stmts)) = statements()\n",
        "            && let Some(MacroArguments::Statements(stmts)) = None::<MacroArguments>\n",
        "macro", "reads_are_dereferenced_where_a_ref_cannot_stand",
    ),
    Mutation(
        "N123", "`self` renamed in an item a macro's arguments declare, which has its own (spec §4.2)",
        "crates/macro/src/captures/self_.rs",
        "                Stmt::Item(item) => item.into_token_stream(),\n",
        "                Stmt::Item(item) => rename_self_tokens(item.into_token_stream(), ArgumentReading::Tokens),\n",
        "macro", "rewriting_self_goes_only_where_the_captures_do",
    ),
    Mutation(
        "N124", "The strings of a macro known to format nothing, as `vec!`, scanned for captures (spec §4.2)",
        "crates/macro/src/captures/mod.rs",
        "                let formats_nothing: bool = known(&mac.path).is_some_and(KnownMacro::formats_nothing);\n",
        "                let formats_nothing: bool = false;\n",
        "macro", "scans_no_string_of_a_known_macro_that_formats_nothing",
    ),
    Mutation(
        "E15", "An output's streams ended under the lock of their sender, which a waker that makes a stream "
        "then takes again (spec §11.4 step 1)",
        "crates/lithia/src/engine/graph/outputs.rs",
        "            let sender: Option<ChangeSender> = streams.lock().take();\n"
        "            drop(sender);\n",
        "            streams.lock().take();\n",
        "lib", "an_outputs_streams_end_with_their_lock_released",
    ),
    Mutation(
        "N125", "A let-chain that opens a macro's arguments read as a `let` statement, so a name it binds is captured "
        "(spec §4.2)",
        "crates/parsing/src/macros.rs",
        "            && !opens_let_chain(&stmts)\n",
        "",
        "macro", "a_let_chain_in_a_macros_arguments_binds_for_the_rest_of_it",
    ),
    Mutation(
        "N126", "A pattern of both literals taken to match no `bool`, so a macro's `let true | false = a && b` is read "
        "as an expression and `a` goes without its `*` (spec §3.1)",
        "crates/parsing/src/macros.rs",
        "found.value == *literal",
        "found.value == *literal && false",
        "macro", "reads_are_dereferenced_where_a_ref_cannot_stand",
    ),
    Mutation(
        "N127", "A keyed node with outputs of other types or options reclaimed (spec §10.1, Keyed nodes)",
        "crates/lithia/src/engine/protocol/reclaim.rs",
        ".eq(outputs.iter().copied())",
        ".count() == outputs.len()",
        "edge", "one_site_with_two_output_types_never_mixes_them",
    ),
    Mutation(
        "N128", "A load a refresh hands an output left to the block's next run, so a write to the output before it does "
        "not drop the load (spec §7.3, §10.1)", "crates/lithia/src/engine/graph/async_block.rs",
        "|load: &&UnstartedLoad| load.load.output.is_some()",
        "|load: &&UnstartedLoad| load.load.output.is_some() && false",
        "edge", "a_write_drops_the_load_a_refresh_brought",
    ),
    Mutation(
        "N129", "The future an async block returns kept as its node's value, though the block could await it (spec §3.1)",
        "crates/macro/src/node/source.rs",
        "    if !target.is_named() && !target.unit_host() {\n        let mut returned: Expr",
        "    if false && !target.is_named() && !target.unit_host() {\n        let mut returned: Expr",
        "macro", "expansions_match_their_snapshots",
    ),
    Mutation(
        "N130", "A field after one that names an earlier field evaluated before it, out of the order written (spec §3.7)",
        "crates/macro/src/node/fields.rs",
        "            after_host |= input",
        "            after_host = input",
        "edge", "fields_are_evaluated_in_the_order_written",
    ),
    Mutation(
        "N131", "What an async block that a keyed block emits reads taken for what the maker reads, so a change of it starts "
        "the load again (spec §4.7)",
        "crates/macro/src/captures/mod.rs",
        "        uses.evaluated |= self.async_blocks == 0;\n",
        "        uses.evaluated = true;\n",
        "edge", "what_an_async_block_reads_without_naming_starts_no_load_again",
    ),
    Mutation(
        "N132", "A field's own key passed over for that of its node of fields (spec §4.7)",
        "crates/macro/src/node/options.rs",
        "    let key: Option<KeyArg> = key.or(shared_key);\n",
        "    let key: Option<KeyArg> = shared_key.or(key);\n",
        "edge", "a_field_with_a_key_starts_over_though_its_node_stays",
    ),
    Mutation(
        "N135", "An output that nothing gives a type left to the compiler, whose error names what `node!` made of it "
        "(spec §4.6)",
        "crates/macro/src/node/hosted.rs",
        "        if !typed && !body.names.contains(&name) {\n",
        "        if false && !typed && !body.names.contains(&name) {\n",
        "macro", "errors_of_outputs_carry_the_specs_messages",
    ),
    Mutation(
        "N136", "Two expressions made of the same taken for one load, so the second never starts (spec §4.7)",
        "crates/macro/src/node/load_inputs.rs",
        "        self.expressions += 1;\n",
        "        self.expressions += 0;\n",
        "edge", "a_load_of_another_expression_starts_though_it_is_made_of_the_same",
    ),
    Mutation(
        "N137", "What an emit gives one output counted for the load of another that names the same local, so which loads "
        "start again depends on the order of its fields (spec §4.7)",
        "crates/macro/src/node/load_inputs.rs",
        "            (true, _) => self.captures.changed.contains(name) || changeable.contains(name) && self.uses(name),\n",
        "            (true, _) => self.captures.changed.contains(name) || self.uses(name),\n",
        "edge", "an_emit_counts_for_another_load_only_where_it_changes_what_that_is_made_of",
    ),
    Mutation(
        "N138", "A `mut` local that an emit changes for one output taken as only read, so a load made of it afterwards never "
        "starts (spec §4.7)",
        "crates/macro/src/node/load_inputs.rs",
        "let is_changeable = |name: &&String| may_borrow || part.captures.bound_mut.contains(*name);\n",
        "let is_changeable = |_: &&String| may_borrow;\n",
        "edge", "an_emit_counts_for_another_load_only_where_it_changes_what_that_is_made_of",
    ),
]

# A test function: its attribute, any others after it, and its name.
TEST: re.Pattern[str] = re.compile(r"#\[(?:\w+::)*test\b[^\]]*\]\s*(?:(?:#\[.*\]|//.*)\s*)*(?:pub )?(?:async )?fn (\w+)")

SUITES: dict[str, list[str]] = {
    "edge": ["-p", "lithia-test", "--test", "edge"],
    "deep_chain": ["-p", "lithia-test", "--test", "deep_chain"],
    "loom": ["-p", "lithia-test", "--test", "loom", "--release"],
    "lib": ["-p", "lithia-core", "--lib"],
    "lib-util": ["-p", "lithia-core", "--lib", "--features", "test-util"],
    "validation": ["-p", "lithia-validation", "--test", "validation"],
    "compile": ["-p", "lithia-validation", "--test", "compile"],
    "macro": ["-p", "lithia-macro", "--lib"],
    "parsing": ["-p", "lithia-parsing", "--lib"],
    "ecosystem": ["-p", "lithia-ecosystem", "--lib"],
    "forms": ["-p", "lithia-parsing", "--test", "forms"],
    "cost": ["-p", "lithia-parsing", "--test", "cost"],
    "doc": ["-p", "lithia-validation", "--doc"],
    "named": ["-p", "lithia-validation", "--test", "named_types"],
}


@contextmanager
def applied(mutation: Mutation, copy: Path) -> Iterator[bool]:
    """Makes `mutation` in `copy` while the block runs; False, and no change, if its code is not found exactly once."""
    originals: dict[Path, str] = {}
    mutated: dict[Path, str] = {}
    found: bool = True
    for file, replacements in mutation.edits().items():
        path: Path = copy / file
        originals[path] = mutated[path] = path.read_text()
        for old, new in replacements:
            found = found and originals[path].count(old) == 1
            mutated[path] = mutated[path].replace(old, new)
    if not found:
        yield False
        return
    try:
        for path, text in mutated.items():
            path.write_text(text)
        yield True
    finally:
        for path, text in originals.items():
            path.write_text(text)


def environment(mutation: Mutation, target: Path) -> dict[str, str]:
    """The environment `mutation` is built in: its suite's cfg, and the target directory for that cfg."""
    loom: bool = mutation.suite == "loom"
    env: dict[str, str] = dict(os.environ)
    env["CARGO_TARGET_DIR"] = str(target / ("loom" if loom else "test"))
    if loom:
        env.update(LOOM)
    return env


def run(mutation: Mutation, copy: Path, target: Path) -> str:
    """Applies `mutation` in `copy`, runs its suite, restores its files; returns the outcome."""
    with applied(mutation, copy) as found:
        if not found:
            return NOT_FOUND
        args: list[str] = ["cargo", "test", "--locked", *SUITES[mutation.suite], "--", mutation.test]
        limit: int = LIMIT_LOOM if mutation.suite == "loom" else LIMIT
        try:
            proc: subprocess.CompletedProcess[str] = subprocess.run(
                args, cwd=copy, env=environment(mutation, target), capture_output=True, text=True, timeout=limit
            )
        except subprocess.TimeoutExpired:
            return "caught (timed out)"
        out: str = proc.stdout + proc.stderr
        if "could not compile" in out:
            return "COMPILE ERROR"
        failed: bool = proc.returncode != 0 and ("FAILED" in out or "panicked" in out)
        return "caught" if failed else "not caught" if proc.returncode == 0 else f"ERROR (exit {proc.returncode})"


def package_of(file: str) -> str:
    """The name of the package whose folder under `crates/` holds `file`."""
    manifest: Path = ROOT.joinpath(*Path(file).parts[:2], "Cargo.toml")
    name: str = tomllib.loads(manifest.read_text())["package"]["name"]
    return name


def compile_errors(mutation: Mutation, copy: Path, target: Path) -> list[str]:
    """What stops `mutation` from compiling, empty if nothing does: `cargo check` of every target of its crates."""
    with applied(mutation, copy) as found:
        if not found:
            return [NOT_FOUND]
        packages: list[str] = sorted({package_of(file) for file in mutation.edits()})
        args: list[str] = ["cargo", "check", "--locked", "--all-targets", "--all-features"]
        for package in packages:
            args += ["-p", package]
        proc: subprocess.CompletedProcess[str] = subprocess.run(
            args, cwd=copy, env=environment(mutation, target), capture_output=True, text=True
        )
        if proc.returncode == 0:
            return []
        lines: list[str] = proc.stderr.splitlines()
        errors: list[str] = [line for line in lines if line.startswith("error") or line.lstrip().startswith("-->")]
        return errors[:6] or lines[-6:]


def git(*args: str) -> str:
    """What `git` prints, run in the workspace."""
    return subprocess.run(["git", *args], cwd=ROOT, stdout=subprocess.PIPE, text=True, check=True).stdout


def changed_files(base: str) -> set[str]:
    """The files that differ from the commit `base`, uncommitted and new ones included."""
    new: str = git("ls-files", "--others", "--exclude-standard")
    return set(git("diff", "--name-only", base).splitlines()) | set(new.splitlines())


def table_entries(script: str) -> dict[str, str]:
    """Each kept mutation's entry in `script`, this file's text, by id, as parsed: its layout does not count."""
    found: dict[str, str] = {}
    for node in ast.walk(ast.parse(script)):
        if isinstance(node, ast.Call) and isinstance(node.func, ast.Name) and node.func.id == "Mutation":
            found[str(ast.literal_eval(node.args[0]))] = ast.dump(node)
    return found


def changed_entries(base: str) -> set[str]:
    """The ids of the kept mutations that are new or differ from their entry in the commit `base`."""
    script: Path = Path(__file__).resolve()
    before: dict[str, str] = table_entries(git("show", f"{base}:{script.relative_to(ROOT).as_posix()}"))
    return {key for key, entry in table_entries(script.read_text()).items() if before.get(key) != entry}


@contextmanager
def workspace_copy() -> Iterator[tuple[Path, Path]]:
    """The copy mutations are made in, holding the working tree's files, and the target directory beside it."""
    target: Path = Path(os.environ.get("LITHIA_MUTATIONS_TARGET", str(ROOT / "target" / "mutations"))).resolve()
    target.mkdir(parents=True, exist_ok=True)
    # One run at a time owns the copy: a second would build the first's mutation.
    with open(target / "src.lock", "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        copy: Path = target / "src"
        mirror(copy)
        yield copy, target


def check_compiles(argv: list[str]) -> int:
    """`--compiles`: reports each chosen mutation that does not compile; 1 if any does not."""
    ids: set[str] = {arg for arg in argv if arg != "--all"}
    unknown: set[str] = ids - {m.id for m in MUTATIONS}
    if unknown:
        print(f"no kept mutation {', '.join(sorted(unknown))}", file=sys.stderr)
        return 2
    chosen: list[Mutation] = [m for m in MUTATIONS if m.id in ids] if ids else MUTATIONS
    if not argv:
        try:
            base: str = git("merge-base", "HEAD", DEVELOPMENT_BRANCH).strip()
        except subprocess.CalledProcessError:
            print(f"no merge base with {DEVELOPMENT_BRANCH}: fetch it, or pass --all or ids", file=sys.stderr)
            return 1
        files: set[str] = changed_files(base)
        edited: set[str] = changed_entries(base)
        chosen = [m for m in MUTATIONS if m.id in edited or files & set(m.edits())]
    broken: list[str] = []
    if chosen:
        with workspace_copy() as (copy, target):
            for mutation in chosen:
                errors: list[str] = compile_errors(mutation, copy, target)
                if errors:
                    broken.append(mutation.id)
                    print(f"FAIL {mutation.id} does not compile: {mutation.what}", flush=True)
                    print("".join(f"     {line}\n" for line in errors), end="", flush=True)
                else:
                    print(f"ok   {mutation.id} compiles", flush=True)
    print(f"{len(chosen) - len(broken)} of {len(chosen)} kept mutations compile"
          + (f"; not {', '.join(broken)}" if broken else ""))
    return 1 if broken else 0


def mirror(copy: Path) -> None:
    """Makes `copy` hold the working tree's files, rewriting only those whose bytes differ and removing the rest.

    A file left alone keeps its time, and one a mutation changed and an interrupted run never took back
    differs, so it is written anew: cargo then rebuilds what any earlier build has stale, and nothing else.
    """
    skipped: set[str] = {"target", ".git"}
    wanted: set[Path] = set()
    for folder, folders, files in os.walk(ROOT):
        here: Path = Path(folder)
        folders[:] = [name for name in folders if name not in skipped and not (here / name).is_symlink()]
        relative: Path = here.relative_to(ROOT)
        (copy / relative).mkdir(parents=True, exist_ok=True)
        for name in files:
            source: Path = here / name
            if name in skipped or not source.is_file():
                continue
            wanted.add(relative / name)
            destination: Path = copy / relative / name
            if not destination.is_file() or destination.read_bytes() != source.read_bytes():
                shutil.copy(source, destination)
    for folder, folders, files in os.walk(copy, topdown=False):
        there: Path = Path(folder)
        for name in files:
            if (there / name).relative_to(copy) not in wanted:
                (there / name).unlink()
        for name in folders:
            if not any((there / name).iterdir()):
                (there / name).rmdir()


def tests_of(suite: str) -> set[str]:
    """The names of the `#[test]` functions in the files the tests of `suite` stand in."""
    args: list[str] = SUITES[suite]
    package: str = args[args.index("-p") + 1]
    folder: Path = next(
        manifest.parent for manifest in ROOT.glob("crates/*/Cargo.toml")
        if tomllib.loads(manifest.read_text())["package"]["name"] == package
    )
    target: str = args[args.index("--test") + 1] if "--test" in args else ""
    files: list[Path] = (
        [folder / "tests" / f"{target}.rs", *folder.glob(f"tests/{target}/**/*.rs")] if target
        else list(folder.glob("src/**/*.rs"))
    )
    return {name for file in files if file.is_file() for name in TEST.findall(file.read_text())}


def stale() -> list[str]:
    """Each kept mutation whose code is not found exactly once in its file, whose test is gone, or whose id repeats."""
    seen: set[str] = set()
    found: list[str] = []
    tests: dict[str, set[str]] = {suite: tests_of(suite) for suite in SUITES}
    for mutation in MUTATIONS:
        for file, replacements in mutation.edits().items():
            text: str = (ROOT / file).read_text()
            for old, _ in replacements:
                count: int = text.count(old)
                if count != 1:
                    found.append(f"{mutation.id}: found {count} times in {file}")
        if mutation.test and not any(mutation.test in name for name in tests[mutation.suite]):
            found.append(f"{mutation.id}: no test of {mutation.suite} is named {mutation.test}")
        if mutation.id in seen:
            found.append(f"{mutation.id}: the id repeats")
        seen.add(mutation.id)
    return found


def main(argv: list[str]) -> int:
    if "--check" in argv:
        problems: list[str] = stale()
        for problem in problems:
            print(f"stale mutation {problem}")
        return 1 if problems else 0
    if "--compiles" in argv:
        return check_compiles([arg for arg in argv if arg != "--compiles"])
    if "--list" in argv:
        for mutation in MUTATIONS:
            print(f"{mutation.id}  {mutation.what}")
        return 0
    part: slice = slice(None)
    if "--part" in argv:
        at: int = argv.index("--part")
        k, n = (int(number) for number in argv[at + 1].split("/"))
        assert 1 <= k <= n, f"no part {k} of {n}"
        part = slice(k - 1, None, n)
        argv = argv[:at] + argv[at + 2:]
    chosen: list[Mutation] = [m for m in MUTATIONS if not argv or m.id in argv][part]
    failed: bool = False
    with workspace_copy() as (copy, target):
        for mutation in chosen:
            outcome: str = run(mutation, copy, target)
            expected: str = "caught" if mutation.caught else "not caught"
            ok: bool = outcome == expected
            failed |= not ok
            print(f"{'ok  ' if ok else 'FAIL'} {mutation.id} {outcome}: {mutation.what}", flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
