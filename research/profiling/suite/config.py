# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""What the suite measures by default, and the rules that sort lithia's functions into phases.

The phase rules name lithia's functions, so they follow the engine: when a report's `unattributed`
share grows, or a phase stops meaning what its name says, update them here.
"""

# Every case the harness has, in its order; `--cases` picks others.
CASES: list[str] = ["deep", "broad", "diamonds", "tree", "avoidable", "create", "parallel", "store", "store-all",
                    "store-split", "store-projections", "store-create", "cell", "store-outputs", "cell-outputs",
                    "write-loop", "hub-drop", "rerun-children", "create-writer", "mesh-create"]
# A sample of every kind of work, for `--quick`.
QUICK: list[str] = ["deep", "broad", "avoidable", "create", "store", "cell-outputs"]
# Timed only: their point is several cores, which one traced core cannot show.
TIMED_ONLY: set[str] = {"parallel"}
# Short and long fixed iterations under callgrind, DHAT and the thread count; one iteration is their
# difference, set-up and tear-down cancelled.
COUNTS: dict[str, tuple[int, int]] = {"create": (5, 25), "store-create": (5, 25), "create-writer": (5, 25),
                                      "write-loop": (3, 13), "hub-drop": (2, 7), "rerun-children": (2, 7)}
DEFAULT_COUNTS: tuple[int, int] = (10, 110)
# Groups of cases the report weighs alike, by the kind of work each does.
GROUPS: dict[str, list[str]] = {
    "runs along a graph": ["deep", "broad", "diamonds", "tree", "avoidable", "store-all", "store-projections"],
    "creation and freeing": ["create", "store-create", "create-writer"],
    "letting go": ["write-loop", "hub-drop", "rerun-children", "mesh-create"],
    "sub-nodes and outputs": ["store", "store-split", "cell", "store-outputs", "cell-outputs"],
}


def counts(case: str) -> tuple[int, int]:
    """The short and long fixed iteration counts of `case`."""
    return COUNTS.get(case, DEFAULT_COUNTS)


# Shortens paths so tables stay readable.
SHORTEN: list[tuple[str, str]] = [
    (r"^/.+?/crates/(?=(lithia|macro|bench)/)", ""),
    (r"^/.+?/harness/[^/]+/(?=bench/)", ""),
    (r"^/root/\.cargo/registry/src/index\.crates\.io-[0-9a-f]+/", ""),
    (r"^/rustc/[0-9a-f]+/library/", "std:"),
    (r"^\./", "libc:"),
]

# Phases by function name, tried in order; the first match wins. Helpers several steps call
# (subscriber lists, writer sets, release records) are left out, so they follow their callers.
PHASES: list[tuple[str, str]] = [
    ("harness", r"^lithia_bench::|^<lithia_bench::workloads::"),
    ("diagnostics", r"lithia::(engine::)?diag::|RateWindow"),
    ("outputs: emit and land", r"lithia::(engine::)?graph::outputs::|lithia::engine::run::emit::|lithia::expand::outputs::|OutputCell|Node<.*?>>::land_item|Node<.*?>>::publish_host"),
    ("sub-nodes", r"lithia::(engine::)?graph::sub_nodes::|lithia::access::|SubNodeStamps|SubNodeSet|(SubNodes|SubNodeRecord)>::(tell|stamp_for|boxed)"
                  r"|(Told|Stabilized)>::changed|lithia_bench::workloads::sub_nodes::differs"),
    ("lifetime and support", r"lithia::(engine::)?lifetime::|take_generation|KeyedSet>::(merge|drain_into)|wake_gated|link::standing"
                             r"|Lineage|lineage|drop_glue::<lithia::(api::handle|handles)::|DropBatch|DropGatherGuard"),
    ("propagation window tokens", r"lithia::(engine::)?graph::(epoch|propagation_window)::(PropagationWindow)?Tokens"
                                  r"|<lithia::(engine::)?graph::(epoch::Epoch|propagation_window::PropagationWindow)>::(close|open|sub)|fast_path::close_later"
                                  r"|SmallVec<\[\(alloc::sync::Arc<lithia::(engine::)?graph::(epoch::Epoch|propagation_window::PropagationWindow)>, u32\); 2\]>"),
    ("flush and scope wait", r"lithia::api::(free::)?flush|Scope>::wait_settled|wait_subtree|tokio::sync::notify"),
    ("write: delivery and framing walk", r"(handles|api::handle)::(SourceNode|SourceHandle)<.*>>::(set|modify|try_modify|update)|(Node|Place|ValueLocation)<.*?>>::write|deliver::deliver_outside|deliver::deliver$"
                                         r"|deliver::deliver_into|propagate::frame|(Sched|SchedulingStateRecord<.*?>)>::open_entry|deliver::deliver_framed|frame_child"
                                         r"|wave_under_way|chain_root|written_children|upgrade_nodes|upgrade_sorted"),
    ("value storage and equality", r"Node<.*?>>::publish|Node<.*?>>::commit|Displaced|arc_swap|read_or_panic|Readable|ArcCell|stamp_version"),
    ("run end", r"lifecycle::finalize|lifecycle::end_first_poll|lifecycle::end_poll"),
    ("run start", r"lifecycle::start_run|lifecycle::begin_run|(Entries|OpenEntriesByPropagationWindow)>::take_where"),
    ("releases and decide", r"propagate::release_children|propagate::decide|propagate::settle|propagate::evaluate"
                            r"|propagate::join_run|parents_changed_since|address_releases|release_or_fold|deliver_children|entry_carry|carry_published"),
    ("delivery after a poll", r"lifecycle::after_poll"),
    ("gathered work (AfterUnlock)", r"protocol::(work|after_unlock)::|lithia::protocol::work::Work"
                                    r"|drop_glue::<lithia::(engine::)?protocol::(work|after_unlock)"),
    ("fast path and run tasks", r"exec::fast_path::|AnyNode>::run_here|AnyNode>::spawn_run|RunFuture<.*?>>::new"
                                r"|drop_glue::<lithia::(engine::)?run::future::RunFuture"),
    ("run poll scaffolding", r"RunFuture<.*?> as core::future::future::Future>::poll|lithia::(engine::)?context::|RunFuture<.*?>>::prepare"
                             r"|drop_glue::<lithia::(engine::)?run::future::RunState|lithia::(engine::)?run::control"),
    ("tokio", r"tokio::|<tokio::"),
]

# Phases by the lithia file that inlined code came from, which win over the function's phase.
FILE_PHASES: list[tuple[str, str]] = [
    ("propagation window tokens", r"^lithia/src/(engine/)?graph/(epoch|propagation_window)\.rs"),
    ("sub-nodes", r"^lithia/src/((engine/)?graph|access)/sub_nodes\.rs|^lithia/src/engine/graph/(told|flicker)\.rs"),
    ("outputs: emit and land", r"^lithia/src/((engine/)?graph/outputs|engine/run/emit|expand/outputs)\.rs"),
    ("lifetime and support", r"^lithia/src/(engine/)?lifetime/"),
    ("diagnostics", r"^lithia/src/(engine/)?diag"),
]

# Kinds by "file:function" of the site, tried in order.
KINDS: list[tuple[str, str]] = [
    ("allocator", r"^libc:malloc/|:__rdl_|:__rust_(alloc|dealloc|realloc)|^std:alloc/src/alloc\.rs|^std:std/src/sys/alloc/"),
    ("memcpy", r"^libc:string/"),
    ("kernel and libc", r"^libc:|^\?\?\?:"),
    ("atomics and Arc counts", r"^std:core/src/sync/atomic\.rs|^std:alloc/src/sync\.rs"),
    ("locks and once cells", r"^parking_lot|^lock_api|^std:std/src/sys/sync/|^std:std/src/sync/|^lithia/src/(engine/)?sync\.rs"),
    ("thread-locals", r"thread_local|^std:std/src/thread/local\.rs"),
    ("collections and moves", r"^smallvec|^std:alloc/src/(vec|collections|raw_vec|boxed|slice)|^std:core/src/(ptr|mem|slice|iter|option|result|cell|cmp|num)"),
    ("tokio code", r"^tokio"),
    ("lithia code", r"^lithia/"),
    ("harness code", r"^bench/"),
]
