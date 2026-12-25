# SPDX-FileCopyrightText: 2026 lithia Authors
# SPDX-License-Identifier: MPL-2.0

"""What a node is made of: the sizes and padding of lithia's records and handles, and the heap each kind of
node keeps while it lives.

Both come from a probe crate built on the engine profiled, not from lithia-bench, so they can be measured on
any engine whose `node!` takes the probe's forms. Sizes come from rustc's `-Z print-type-sizes` (on a stable
compiler through `RUSTC_BOOTSTRAP`, for measuring only), printed while building lithia itself and the probe's
library, which makes every kind of node, so generic records such as `Node<u64>` are laid out too. The heap
comes from DHAT: the probe's `hold` program makes a short and a long count of nodes of one kind, lets them
settle and exits with them alive, and the bytes and blocks still allocated at exit, the long count's less the
short's, divided by the difference, are one node's. It forgets each handle rather than keeping it on the heap,
so a handle's bytes are its type's size alone.
"""

import os
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

from .build import held
from .dhat import sites

# The records and handles reported, by name without module paths, with what each is. A pattern matches a
# whole name; where several types match one, as the stamp record's sizes do, the smallest is reported. A label
# of `{}` reports every match, each under its own name, as a record composed per kind of node has one type a kind.
TYPES: list[tuple[str, str, str]] = [
    ("ArcInner<Node<u64>>", r"ArcInner<Node<u64>>", "a node's allocation: its record and the Arc's counts"),
    ("Node<u64>", r"Node<u64>", "the node record"),
    ("Header", r"Header", "the record's header"),
    ("Sched", r"Sched|SchedulingState", "scheduling state, under the node's scheduling lock (SchedulingState since)"),
    ("Identity", r"Identity", "a domain every node has: what it is, fixed as it is made"),
    ("VisibleState", r"VisibleState", "a domain every node has: phase, error, version, stamps and streams"),
    ("Scheduling", r"Scheduling", "a domain every node has: its current run, write lock and scheduling lock"),
    ("Lifetime", r"Lifetime|Sustainers",
     "a domain every node has: counts, support, its creation and disposal (Sustainers for a while)"),
    ("Diagnostics", r"Diagnostics|DiagState", "a domain every node has: what its diagnostics track (DiagState before)"),
    ("Entry", r"Entry|OpenEntry", "one propagation window's entry in the scheduling state (OpenEntry since)"),
    ("Release", r"Release", "a release one node hands another"),
    ("SubNodes", r"SubNodes|Ports|SubNodeRecord",
     "the sub-node box: reads of parents' sub-nodes and outputs (Ports before 1.0.0-rc.4, SubNodeRecord since)"),
    ("stamp record", r"(Slots|StampRecord)<\[(Atomic|AtomicBitsCell)<Stamp>; \d+\]>", "a plain node's stamp record, the smallest size"),
    ("SourceHandle<u64>", r"SourceHandle<u64>|SourceNode<u64>",
     "a source node's handle (SourceNode before 1.0.0-rc.4)"),
    ("DerivedHandle<u64>", r"DerivedHandle<u64>|DerivedNode<u64>",
     "a derived node's handle (DerivedNode before 1.0.0-rc.4)"),
    ("Accessor<u64>", r"Accessor<u64>", "a read-only handle"),
    ("Ref<u64>", r"Ref<u64>", "a value read"),
    ("HandleCount", r"HandleCount|HandleAnchoring", "a handle's share of its node's count (HandleAnchoring since)"),
    # A record composed of the parts each kind of node has (since the node-size round's parts-per-kind).
    ("{}", r"ArcInner<Node<u64, .+>>", "one kind's allocation: its record and the Arc's counts"),
    ("{}", r"Node<u64, .+>", "one kind's node record"),
    ("{}", r"Typed<u64, .+>", "one kind's value and code"),
    ("{}", r"Node<(Sync|Async), .+>", "one form's node record: the domains every node has, and one field a part"),
    ("{}", r"HeaderRecord<.+>", "a header: the core every node has, and one kind's tail (none for dyn HeaderTail)"),
    ("{}", r"KindTail<.+>", "the parts that end one kind's header, its scheduling lock last"),
    ("{}", r"(SchedRecord|SchedulingStateRecord)<.+>", "scheduling state under the lock, and one kind's run part"),
    ("ParentEdges", r"ParentEdges|InputEdges", "a part: the parents, their edges and the chain root (InputEdges since)"),
    ("RunSchedule", r"RunSchedule", "a part: the run state under the scheduling lock"),
    ("BodyState", r"BodyState", "a part: what a body keeps between runs"),
    ("NamedOutputs", r"NamedOutputs", "a part: a host-node's output cells and its own value's stamp"),
    ("{}", r"BodyAndValue<.+>", "a part: a node's value, comparator and code"),
    ("AsyncBlock", r"AsyncBlock", "a part: an async source block's run id and lease"),
    ("CreatedInRun", r"CreatedInRun", "a part: a node created in a run, its creator, lineage and holder"),
    ("KeyedIdentity", r"KeyedIdentity|KeyAndCapturedInputs", "a part: a keyed node's key, inputs and value type (KeyAndCapturedInputs since)"),
    ("CreatorState", r"CreatorState", "a part: a creator's generations, under its scheduling lock"),
]
# The kinds of node the probe's `hold` makes, with what one of them is.
KINDS: dict[str, str] = {
    "source": "a source node of a u64, its handle kept",
    "derived": "a derived node of one parent, run once, its handle kept",
    "rerun": "a derived node of one parent, run again by a write to it, its handle kept",
    "effect": "an effect of one parent, run once and held by support",
    "outputs": "a derived host-node with two outputs it emits, run once, kept",
    "fields": "a sub-graph of two source fields and a derived one, run once, kept",
    "keyed": "a keyed source created in a run, kept by its creator",
    "created": "a derived node of one parent created in a run, run once, kept by its creator",
    "async": "an async source block that has finished, its handle kept",
    "writer": "an effect of one parent whose body writes a source, run once, held by support",
}
# Nodes made under DHAT, short and long; powers of two, so lists that double, such as a parent's
# subscribers, are full at both and add no slack of their own to the difference.
HELD_COUNTS: tuple[int, int] = (128, 1024)
PROBE: str = """#![allow(warnings)]
use lithia::node;

/// Every kind of node and handle, so the probe lays out their generic records.
pub fn probe() {
    let s = node!(0u64);
    let d = node!(|s| *s.get() + 1);
    let e = node!(|s| {
        let _ = s.get();
    });
    let a = s.accessor();
    let v = s.get();
    let o = node!(|s| (low, high) {
        emit { low: *s.get() % 2 };
        emit { high: *s.get() / 2 };
    });
    let f = node!(w: 1u64, h: 3u64, area: node!(|w, h| *w.get() * *h.get()));
    let k = node!(1u64, { key: 0u8 });
    let b = node!(async { 1u64 });
    let t = node!(0u64);
    let w = node!(|s| t.set(*s.get()));
    std::hint::black_box((&s, &d, &e, &a, &v, &o, &f, &k, &b, &w));
}
"""
# Frames the heap is charged to: lithia's and the hold program's own.
OURS: str = r"lithia|\bhold::"
HOLD: str = """#![allow(warnings)]
use lithia::node;
use std::sync::atomic::{AtomicU64, Ordering};

/// How many nodes a creator's run makes, read in its body rather than captured.
static COUNT: AtomicU64 = AtomicU64::new(0);

/// Makes `--nodes` nodes of one kind, lets them settle and exits with every one alive: `hold derived 1024`.
#[lithia::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let kind: String = args[1].clone();
    let count: u64 = args[2].parse::<u64>().unwrap();
    COUNT.store(count, Ordering::SeqCst);
    // Untyped, as the handle's name differs across the versions profiled (SourceNode before 1.0.0-rc.4).
    let parent = node!(0u64);
    let target = node!(0u64);
    // One creator whose run makes every node, for the kinds that only a run creates.
    match kind.as_str() {
        "keyed" => std::mem::forget(node!(|parent| {
            let _ = parent.get();
            for key in 0..COUNT.load(Ordering::SeqCst) {
                std::mem::forget(node!(key, { key: key }));
            }
        })),
        "created" => std::mem::forget(node!(|parent| {
            let _ = parent.get();
            for _ in 0..COUNT.load(Ordering::SeqCst) {
                std::mem::forget(node!(|parent| *parent.get()));
            }
        })),
        _ => {}
    }
    for value in 0..count {
        match kind.as_str() {
            "keyed" | "created" => break,
            "async" => std::mem::forget(node!(async { 1u64 })),
            "writer" => drop(node!(|parent| target.set(*parent.get()))),
            "source" => std::mem::forget(node!(value)),
            "derived" | "rerun" => std::mem::forget(node!(|parent| *parent.get())),
            "effect" => drop(node!(|parent| {
                let _ = parent.get();
            })),
            "outputs" => std::mem::forget(node!(|parent| (low, high) {
                emit { low: *parent.get() % 2 };
                emit { high: *parent.get() / 2 };
            })),
            "fields" => std::mem::forget(node!(w: 1u64, h: 3u64, area: node!(|w, h| *w.get() * *h.get()))),
            other => panic!("no kind {other}"),
        }
    }
    lithia::flush().await;
    if kind == "rerun" {
        parent.set(1);
        lithia::flush().await;
    }
    std::process::exit(0);
}
"""
Layout = dict[str, object]


def short(name: str) -> str:
    """A type's name without module paths: `alloc::sync::ArcInner<lithia::graph::node::Node<u64>>` is
    `ArcInner<Node<u64>>`."""
    return re.sub(r"\b(?:[A-Za-z_][A-Za-z0-9_]*::)+", "", name)


def parse(output: str, ours: set[str]) -> dict[str, Layout]:
    """Every type -Z print-type-sizes reports whose path starts with `lithia::` or one of `ours`, lithia's
    modules as lithia's own build names them: size, alignment, padding and fields, by name without paths."""
    types: dict[str, Layout] = {}
    current: Layout | None = None
    for line in output.splitlines():
        head: re.Match[str] | None = re.match(r"print-type-size type: `(.+)`: (\d+) bytes, alignment: (\d+) bytes", line)
        if head is not None:
            name: str = head.group(1)
            first: str = name.split("::", 1)[0]
            current = None
            # Crates lithia re-exports for its macro's output, such as tokio, are not lithia's types.
            if ("lithia::" in name or first in ours) and not name.startswith("lithia::__private::"):
                key: str = short(name)
                if key not in types:
                    current = {"size": int(head.group(2)), "align": int(head.group(3)), "padding": 0, "fields": []}
                    types[key] = current
            continue
        if current is None:
            continue
        field: re.Match[str] | None = re.match(r"print-type-size {5}field `\.?([^`]+)`: (\d+) bytes", line)
        padding: re.Match[str] | None = re.match(r"print-type-size {5}(?:end )?padding: (\d+) bytes", line)
        if field is not None:
            current["fields"].append([field.group(1), int(field.group(2))])  # type: ignore[attr-defined]
        elif padding is not None:
            current["padding"] = int(str(current["padding"])) + int(padding.group(1))
        elif re.match(r"print-type-size {5}variant ", line):
            current["fields"] = []
            current["padding"] = 0
            current = None
    return types


def chosen(types: dict[str, Layout]) -> dict[str, Layout]:
    """The types of `TYPES` found in `types`, in its order, each with what it is and the name it was found by."""
    found: dict[str, Layout] = {}
    for label, pattern, what in TYPES:
        matches: list[str] = [name for name in types if re.fullmatch(pattern, name)]
        if label == "{}":
            for name in sorted(matches):
                found[name] = {**types[name], "name": name, "what": what}
        elif matches:
            name = min(matches, key=lambda n: int(str(types[n]["size"])))
            found[label] = {**types[name], "name": name, "what": what}
    return found


def modules(engine: Path) -> set[str]:
    """lithia's top-level modules at `engine`, the first part of the paths its own build prints."""
    source: Path = engine / "crates/lithia/src"
    return {p.stem for p in source.iterdir() if p.suffix == ".rs" and p.stem != "lib"} | {
        p.name for p in source.iterdir() if p.is_dir()}


def manifest(engine: Path) -> str:
    return (f'[package]\nname = "lithia-layout-probe"\nversion = "0.0.0"\nedition = "2024"\npublish = false\n\n'
            f'[workspace]\n\n[lib]\npath = "lib.rs"\n\n[[bin]]\nname = "hold"\npath = "hold.rs"\n\n[dependencies]\n'
            f'lithia = {{ package = "lithia-core", path = "{(engine / "crates/lithia").as_posix()}" }}\n'
            'tokio = { version = "1", features = ["full"] }\n')


def probe_crate(engine: Path, work: Path) -> tuple[Path, list[str], dict[str, str]]:
    """The probe crate on `engine`, written afresh: its folder, the arguments that name it to cargo, and the
    environment it builds in."""
    probe: Path = work / "layout" / "probe"
    probe.mkdir(parents=True, exist_ok=True)
    (probe / "Cargo.toml").write_text(manifest(engine), encoding="utf-8", newline="\n")
    (probe / "lib.rs").write_text(PROBE, encoding="utf-8", newline="\n")
    (probe / "hold.rs").write_text(HOLD, encoding="utf-8", newline="\n")
    lockfile: Path = engine / "Cargo.lock"
    if lockfile.exists():
        (probe / "Cargo.lock").write_bytes(lockfile.read_bytes())
    env: dict[str, str] = {**os.environ, "RUSTC_BOOTSTRAP": "1", "CARGO_TARGET_DIR": str(work / "layout" / "target"),
                           "CARGO_INCREMENTAL": "0", "CARGO_PROFILE_RELEASE_DEBUG": "line-tables-only"}
    return probe, ["--manifest-path", str(probe / "Cargo.toml")], env


def type_sizes(engine: Path, work: Path, lock: Path | None) -> dict[str, Layout]:
    """The reported types' layouts at `engine`: lithia built with -Z print-type-sizes, then the probe."""
    probe, where, env = probe_crate(engine, work)
    cargo: list[str] = ["cargo", "--quiet"]
    printed: list[str] = []
    with held(lock):
        # Cleaned first, so both are built again and print their layouts.
        subprocess.run([*cargo, "clean", "-p", "lithia-core", "-p", "lithia-layout-probe", *where], cwd=probe, env=env,
                       capture_output=True)
        for package in (["-p", "lithia-core"], []):
            done: subprocess.CompletedProcess[str] = subprocess.run(
                [*cargo, "rustc", *package, "--lib", *where, "--", "-Zprint-type-sizes"], cwd=probe, env=env,
                capture_output=True, encoding="utf-8")
            if done.returncode != 0:
                sys.exit(f"profile: the layout probe failed to build:\n{done.stderr[-3000:]}")
            printed.append(done.stdout)
    return chosen(parse("\n".join(printed), modules(engine)))


def hold_program(engine: Path, work: Path, lock: Path | None) -> Path:
    """The probe's `hold` program on `engine`, built in release with line tables, copied out of the build."""
    probe, where, env = probe_crate(engine, work)
    with held(lock):
        done: subprocess.CompletedProcess[str] = subprocess.run(
            ["cargo", "--quiet", "build", "--release", "--bin", "hold", *where], cwd=probe, env=env, capture_output=True,
            encoding="utf-8")
        if done.returncode != 0:
            sys.exit(f"profile: the layout probe's hold program failed to build:\n{done.stderr[-3000:]}")
        binary: Path = work / "layout" / f"hold-{engine.name}"
        binary.write_bytes((work / "layout" / "target" / "release" / "hold").read_bytes())
        binary.chmod(0o755)
    return binary


def run_held(binary: Path, out: Path, lock: Path | None) -> None:
    """Writes OUT/held-<kind>-<n>.dhat for every kind at both counts, unless already there."""
    for kind in KINDS:
        for n in HELD_COUNTS:
            target: Path = out / f"held-{kind}-{n}.dhat"
            if target.exists():
                continue
            with held(lock):
                done: subprocess.CompletedProcess[str] = subprocess.run(
                    ["valgrind", "--tool=dhat", f"--dhat-out-file={target}", str(binary), kind, str(n)],
                    capture_output=True, encoding="utf-8")
            if done.returncode != 0:
                target.unlink(missing_ok=True)
                raise RuntimeError(f"DHAT failed holding {kind}:\n{done.stderr[-1500:]}")


def per_node(out: Path, kind: str) -> dict[str, object]:
    """One node's bytes and blocks still allocated, in all and by site."""
    short_n, long_n = HELD_COUNTS
    # The probe's own frames count as lithia's, so a node's body closure is charged where it is made.
    long: dict[str, tuple[int, int]] = sites(out / f"held-{kind}-{long_n}.dhat", "ebk", "eb", OURS)
    small: dict[str, tuple[int, int]] = sites(out / f"held-{kind}-{short_n}.dhat", "ebk", "eb", OURS)
    by_site: dict[str, dict[str, float]] = defaultdict(dict)
    for site in set(long) | set(small):
        a: tuple[int, int] = long.get(site, (0, 0))
        b: tuple[int, int] = small.get(site, (0, 0))
        blocks: float = (a[0] - b[0]) / (long_n - short_n)
        size: float = (a[1] - b[1]) / (long_n - short_n)
        if abs(size) >= 4:
            by_site[site] = {"allocations": blocks, "bytes": size}
    return {"what": KINDS[kind], "allocations": sum(v["allocations"] for v in by_site.values()),
            "bytes": sum(v["bytes"] for v in by_site.values()), "sites": dict(by_site)}


def heap_kept(raw: Path) -> dict[str, dict[str, object]] | None:
    """Each kind of node's heap from the traces in `raw`, or None unless every one is there."""
    if any(not (raw / f"held-{k}-{n}.dhat").exists() for k in KINDS for n in HELD_COUNTS):
        return None
    return {kind: per_node(raw, kind) for kind in KINDS}


def measure(engine: Path, raw: Path, work: Path, lock: Path | None, heap: bool) -> Layout:
    """The reported types' layouts at `engine` and, with `heap`, the heap each kind of node keeps."""
    print("  layout: type sizes", flush=True)
    result: Layout = {"types": type_sizes(engine, work, lock)}
    if heap:
        print("  layout: heap kept by each kind of node", flush=True)
        if heap_kept(raw) is None:
            run_held(hold_program(engine, work, lock), raw, lock)
        result["held"] = heap_kept(raw)
    return result
