// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Outputs and fields: declaring, reading and depending on them.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use lithia::{DerivedHandle, Readable, SourceHandle, State, node};
use tokio::sync::{Notify, mpsc};

use crate::common::{counter, runs};

lithia::__lita_access!("15fc9ad9");
use lithia_access::{Options, SubNode, SubNodeSet};

const QUOTIENT: SubNode = SubNode::part(0);
const PARITY: SubNode = SubNode::part(1);

/// The sub-nodes of a quotient and a parity: those in which a new pair differs from the old.
fn halves(old: &(u32, u32), new: &(u32, u32)) -> SubNodeSet {
    let quotient: SubNodeSet = if old.0 != new.0 { QUOTIENT.into() } else { SubNodeSet::EMPTY };
    if old.1 != new.1 { quotient.with(PARITY) } else { quotient }
}

/// Case BX: a reader of one sub-node of a node reruns only when that sub-node changes, and a reader of
/// its state stamp when its state does (spec §7.6).
// A plain child reads the values whole.
#[lithia::test]
async fn case_bx_a_sub_node_reader_reruns_for_its_sub_node() {
    let n: SourceHandle<i32> = node!(1);
    let cell: DerivedHandle<(u32, u32)> = node!(
        |n| {
            let input: i32 = *n.get();
            assert!(input > 0, "not positive");
            ((100 / input) as u32, (input % 2) as u32)
        },
        { __layer: |o: Options<(u32, u32)>| lithia_access::sub_nodes(o, 2, halves) },
    );
    let (parity, state, plain): (Arc<AtomicU32>, Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
    let _parity: DerivedHandle<u32> = node!(
        |cell| {
            parity.fetch_add(1, Ordering::SeqCst);
            cell.get().1
        },
        { __layer: |o: Options<u32>| lithia_access::reads(o, &[&[PARITY]]) },
    );
    let failed: DerivedHandle<bool> = node!(
        |cell| {
            state.fetch_add(1, Ordering::SeqCst);
            cell.node.state().get() == State::Failed
        },
        { __layer: |o: Options<bool>| lithia_access::reads(o, &[&[SubNode::STATE]]) },
    );
    let _plain: DerivedHandle<u32> = node!(|cell| {
        plain.fetch_add(1, Ordering::SeqCst);
        cell.get().0
    });
    lithia::flush().await;
    let runs = || -> [u32; 3] { [&parity, &state, &plain].map(|r: &Arc<AtomicU32>| r.load(Ordering::SeqCst)) };
    assert_eq!(runs(), [1, 1, 1]);
    n.set(3); // the quotient changes; the parity and the state do not
    lithia::flush().await;
    assert_eq!(runs(), [1, 1, 2]);
    n.set(0); // the cell fails: its state changes, its value does not
    lithia::flush().await;
    assert_eq!((runs(), *failed.get()), ([1, 2, 2], true));
    n.set(2); // recovers: the parity and the quotient change, and the state
    lithia::flush().await;
    assert_eq!((runs(), *failed.get()), ([2, 3, 3], false));
}

/// Case BZ: a derived node's `emit` changes only the outputs it names: readers of outputs not emitted do not run, and a
/// reader of two outputs settles on each run whole (spec §3.7).
#[lithia::test]
async fn case_bz_emit_changes_only_the_outputs_it_names() {
    let n: SourceHandle<u32> = node!(1);
    let split = node!(|n| (low, high) {
        let v: u32 = *n.get();
        emit { low: v % 10 };
        if v >= 10 {
            emit { high: v / 10 };
        }
    });
    let (low_runs, high_runs, pair_runs): (Arc<AtomicU32>, Arc<AtomicU32>, Arc<AtomicU32>) =
        (counter(), counter(), counter());
    let seen: Arc<Mutex<Vec<(u32, u32)>>> = Arc::default();
    let _low: DerivedHandle<u32> = node!(|split.low| {
        low_runs.fetch_add(1, Ordering::SeqCst);
        *split.low.get()
    });
    let _high: DerivedHandle<u32> = node!(|split.high| {
        high_runs.fetch_add(1, Ordering::SeqCst);
        *split.high.get()
    });
    let _pair: DerivedHandle<()> = node!(|split.low, split.high| {
        pair_runs.fetch_add(1, Ordering::SeqCst);
        seen.lock().unwrap().push((*split.low.get(), *split.high.get()));
    });
    lithia::flush().await;
    let all = || -> [u32; 3] { [runs(&low_runs), runs(&high_runs), runs(&pair_runs)] };
    assert_eq!(all(), [1, 1, 1]);
    n.set(2); // low changes; high is not emitted
    lithia::flush().await;
    assert_eq!(all(), [2, 1, 2]);
    n.set(12); // low is emitted equal; high changes
    lithia::flush().await;
    assert_eq!(all(), [2, 2, 3]);
    n.set(35); // both change, in one run
    lithia::flush().await;
    assert_eq!(all(), [3, 3, 4]);
    assert_eq!(*seen.lock().unwrap(), vec![(1, 0), (2, 0), (2, 1), (5, 3)]);
}

/// Holds the async body of Case CA until the case has seen its outputs pending.
static SOURCE_BODY_GATE: LazyLock<Notify> = LazyLock::new(Notify::new);

/// Case CA: a source node with outputs runs its body when it is created: emitted outputs start with their values, `Ready`,
/// and the others with `init`, `Pending` until something gives them a value; a block without outputs gives its node what it
/// emits, as its body does (spec §3.1, §3.7).
#[lithia::test]
async fn case_ca_a_source_body_runs_at_creation() {
    let source = node!((a: u32, b: u32, c { init: 9u32 }) {
        emit { a: 3, b: 4 };
    });
    assert_eq!((*source.a.get(), *source.b.get(), *source.c.get()), (3, 4, 9));
    assert!(source.a.node.state().get() == State::Ready);
    assert!(source.c.node.state().get() == State::Pending); // never emitted, though the body has ended
    let both = node!((a) { emit { node: 5u32, a: 6u32 } });
    let alone: SourceHandle<u32> = node!({ emit { node: 5 } });
    let filtered: SourceHandle<u32> = node!({
        if *both.a.get() > 9 {
            emit { node: 1 }
        }
    });
    let returned: SourceHandle<u32> = node!({
        emit { node: 1 };
        2
    });
    assert_eq!([*alone.get(), *both.node.get(), *filtered.get(), *returned.get()], [5, 5, 0, 2]);
    let later = node!((x { init: 1u32 }) async {
        SOURCE_BODY_GATE.notified().await;
        emit { x: 2 };
    });
    assert_eq!(*later.x.get(), 1);
    assert!(later.x.node.state().get() == State::Pending);
    SOURCE_BODY_GATE.notify_one();
    lithia::testing::settled(&later.x).await;
    assert_eq!(*later.x.get(), 2);
    assert!(later.x.node.state().get() == State::Ready);
}

/// Waits for `node` to hold `want`, through its stream: a body that keeps running never settles.
async fn until(node: &impl Readable<Value = u32>, want: u32) {
    let mut stream: lithia::Changes<u32> = node.changes();
    while let Some(value) = stream.next().await {
        if *value == want {
            return;
        }
    }
}

/// Case CB: a source output is a source node: a write never stops the body, the body's next emit replaces it, the later
/// of the two is kept, and a write after creation replaces the creation run's emits (spec §3.7).
#[lithia::test]
async fn case_cb_a_write_to_an_output_never_stops_the_body() {
    let (tx, mut rx): (mpsc::UnboundedSender<u32>, mpsc::UnboundedReceiver<u32>) = mpsc::unbounded_channel();
    let meter = node!((level: u32, peak: u32) async move {
        let mut top: u32 = 0;
        while let Some(v) = rx.recv().await {
            top = top.max(v);
            emit { level: v, peak: top };
        }
    });
    tx.send(4).unwrap();
    until(&meter.level, 4).await;
    until(&meter.peak, 4).await; // each name of an emit is a write of its own
    assert_eq!((*meter.level.get(), *meter.peak.get()), (4, 4));
    meter.level.set(1); // written from outside: the body keeps running
    lithia::flush().await;
    assert_eq!((*meter.level.get(), *meter.peak.get()), (1, 4));
    let level: SourceHandle<u32> = meter.level.clone(); // an output is a source node
    level.update(|v: &u32| v + 1);
    lithia::flush().await;
    assert_eq!(*meter.level.get(), 2);
    tx.send(6).unwrap(); // the body's next emit replaces the written value
    until(&meter.level, 6).await;
    until(&meter.peak, 6).await;
    assert_eq!((*meter.level.get(), *meter.peak.get()), (6, 6));
    let created = node!((x: u32) { emit { x: 1 } });
    created.x.set(5); // the creation run published before node! returned: the write replaces its emit
    lithia::flush().await;
    assert_eq!(*created.x.get(), 5);
}

/// A future for a field of Case CC.
async fn fetch(id: u32) -> u32 {
    id * 10
}

/// Case CC: a node of fields: each field any `node!` form, written bare or in `node!(…)`, a field naming the fields
/// before it, and `node!(node!(b: 5))` the same as `node!(b: 5)` (spec §3.7).
#[lithia::test]
async fn case_cc_fields_are_nodes_naming_the_fields_before_them() {
    let w: u32 = 100; // shadowed inside the fields by the field `w`
    let shared: SourceHandle<u32> = node!(9);
    let rect = node!(
        w: 2u32,
        h: 3u32,
        area: node!(|w, h| *w.get() * *h.get()),
        loaded: node!(fetch(4), { init: 0 }),
        given: shared.clone(),
    );
    assert_eq!(w, 100);
    lithia::testing::settled(&rect.area).await;
    assert_eq!(*rect.area.get(), 6);
    rect.w.set(4);
    lithia::flush().await;
    assert_eq!(*rect.area.get(), 12);
    lithia::testing::settled(&rect.loaded).await;
    assert_eq!(*rect.loaded.get(), 40);
    shared.set(10); // a field that is a node already is that node
    assert_eq!(*rect.given.get(), 10);
    let one = node!(node!(b: 5u32));
    assert_eq!(*one.b.get(), 5);
    one.b.set(6);
    assert_eq!(*one.b.get(), 6);
    // Written bare, a field is read as `node!` reads its own input: sub-node paths, renames, outputs.
    let pair = node!(x: 12u32, y: 2u32);
    let bare = node!(
        x1: |pair.x| *pair.x.get() + 1,
        y2: |pair.y as why| *why.get() * 2,
        both: |x1, y2| *x1.get() + *y2.get(),
        split: |pair.x| (low, high) {
            emit { low: *pair.x.get() % 10, high: *pair.x.get() / 10 };
        },
        kept: (|n: u32| n + 1),
    );
    lithia::testing::settled(&bare.both).await;
    lithia::testing::settled(&bare.split).await;
    assert_eq!((*bare.x1.get(), *bare.y2.get(), *bare.both.get()), (13, 4, 17));
    assert_eq!((*bare.split.low.get(), *bare.split.high.get()), (2, 1));
    assert_eq!((*bare.kept.get())(1), 2); // parentheses store the closure, as `node!((f))` does
    pair.x.set(25);
    lithia::flush().await;
    assert_eq!((*bare.x1.get(), *bare.both.get()), (26, 30));
    assert_eq!((*bare.split.low.get(), *bare.split.high.get()), (5, 2));
}

/// Case CD: a dependency on an output, `|b.c|`, reruns only when that output changes, and one on `|b|` only when `b`'s
/// own value does; `|b.c as color|` gives the body `color` alone (spec §3.7).
#[lithia::test]
async fn case_cd_a_dependency_on_an_output_reads_that_output_alone() {
    let n: SourceHandle<u32> = node!(1);
    let b = node!(|n| (parity, whole) {
        emit { parity: *n.get() % 2, whole: *n.get() };
        *n.get() * 10
    });
    let (direct, renamed): (Arc<AtomicU32>, Arc<AtomicU32>) = (counter(), counter());
    let x: DerivedHandle<u32> = node!(|b.parity| {
        direct.fetch_add(1, Ordering::SeqCst);
        *b.parity.get()
    });
    let y: DerivedHandle<u32> = node!(|b.parity as odd| {
        renamed.fetch_add(1, Ordering::SeqCst);
        *odd.get() + 1
    });
    lithia::flush().await;
    assert_eq!((runs(&direct), runs(&renamed)), (1, 1));
    n.set(3); // parity is still 1; whole and b's own value change
    lithia::flush().await;
    assert_eq!((runs(&direct), runs(&renamed)), (1, 1));
    n.set(4); // parity changes
    lithia::flush().await;
    assert_eq!((runs(&direct), runs(&renamed)), (2, 2));
    assert_eq!((*x.get(), *y.get(), *b.node.get()), (0, 1, 40));
    let hundreds = node!(|n| (exact) {
        emit { exact: *n.get() };
        *n.get() / 100
    });
    let whole: Arc<AtomicU32> = counter();
    let _z: DerivedHandle<u32> = node!(|hundreds| {
        whole.fetch_add(1, Ordering::SeqCst);
        *hundreds.node.get()
    });
    lithia::flush().await;
    n.set(5); // only the output changes: a dependency on the node itself does not rerun
    lithia::flush().await;
    assert_eq!((runs(&whole), *hundreds.exact.get()), (1, 5));
    n.set(500);
    lithia::flush().await;
    assert_eq!(runs(&whole), 2);
}

/// The struct a body of Case CF returns.
#[derive(Clone, Debug, Default, PartialEq)]
struct Point {
    x: u32,
    y: u32,
}

/// Case CF: `|x| name { … }` declares an output with a body, and a body returns a struct literal in parentheses
/// (spec §3.1, §3.7).
// The refused form, braces only a struct literal can hold, is in `compile_errors/outputs_and_fields`.
#[lithia::test]
async fn case_cf_a_name_and_a_block_declare_an_output() {
    let n: SourceHandle<u32> = node!(1);
    let next = node!(|n| following { emit { following: *n.get() + 1 } });
    let point: DerivedHandle<Point> = node!(|n| (Point { x: *n.get(), y: 0 }));
    lithia::flush().await;
    assert_eq!(*next.following.get(), 2);
    assert_eq!(*point.get(), Point { x: 1, y: 0 });
}

/// Holds an async body of the case until it has seen its outputs pending.
static PENDING_OUTPUT_GATE: LazyLock<Notify> = LazyLock::new(Notify::new);

/// Case CG: an output is pending with `init`, or its type's default, until its first value, whatever its body does; then
/// no run changes its state but by an emit, and a panic fails those whose `resilience` says so (spec §3.7 rule 5).
#[lithia::test]
async fn case_cg_an_output_is_pending_until_first_emitted() {
    let n: SourceHandle<u32> = node!(0);
    let g = node!(|n| (always, sometimes { init: 7u32 }, defaulted { resilience: NONE }) {
        let v: u32 = *n.get();
        // Before the emits: they are writes, which land before a panic that comes after them (Case AE).
        assert!(v != 5, "five");
        emit { always: v };
        if v > 1 {
            emit { sometimes: v, defaulted: v };
        }
    });
    let states = || {
        [g.always.node.state(), g.sometimes.node.state(), g.defaulted.node.state()]
            .map(|state: lithia::StateReader| *state.get())
    };
    lithia::flush().await;
    assert_eq!(states(), [State::Ready, State::Pending, State::Pending], "a body that ends gives no value");
    assert_eq!((*g.always.get(), *g.sometimes.get(), *g.defaulted.get()), (0, 7, 0));
    n.set(5); // the body panics: `defaulted` fails with it, and the others are as they were
    lithia::flush().await;
    assert_eq!(states(), [State::Ready, State::Pending, State::Failed]);
    n.set(1); // recovered: `defaulted` still waits for its first value
    lithia::flush().await;
    assert_eq!(states(), [State::Ready, State::Pending, State::Pending]);
    n.set(7); // `sometimes` is emitted its init: equal, and a success all the same
    lithia::flush().await;
    assert_eq!(states(), [State::Ready; 3]);
    assert_eq!((*g.sometimes.get(), *g.defaulted.get()), (7, 7));

    let waits = node!(|n| (first, second { init: 9u32 }, never { init: 1u32 }) {
        emit { first: *n.get() };
        PENDING_OUTPUT_GATE.notified().await;
        emit { second: *n.get() };
    });
    let states = || {
        [waits.first.node.state(), waits.second.node.state(), waits.never.node.state()]
            .map(|state: lithia::StateReader| *state.get())
    };
    for (value, second) in [(7, State::Pending), (8, State::Ready)] {
        n.set(value);
        lithia::flush().await;
        assert_eq!((states(), *waits.first.get()), ([State::Ready, second, State::Pending], value));
        PENDING_OUTPUT_GATE.notify_one();
        lithia::testing::settled(&waits).await;
        assert_eq!(
            (states(), *waits.second.get(), *waits.never.get()),
            ([State::Ready, State::Ready, State::Pending], value, 1)
        );
    }
}

/// Case CH: a node of 200 outputs: a write of one runs only that output's readers (spec §3.7, §7.6).
#[lithia::test]
async fn case_ch_any_number_of_outputs() {
    let big = node!(f0: 0u32, f1: 0u32, f2: 0u32, f3: 0u32, f4: 0u32, f5: 0u32, f6: 0u32, f7: 0u32, f8: 0u32, f9: 0u32, f10: 0u32, f11: 0u32, f12: 0u32, f13: 0u32, f14: 0u32, f15: 0u32, f16: 0u32, f17: 0u32, f18: 0u32, f19: 0u32, f20: 0u32, f21: 0u32, f22: 0u32, f23: 0u32, f24: 0u32, f25: 0u32, f26: 0u32, f27: 0u32, f28: 0u32, f29: 0u32, f30: 0u32, f31: 0u32, f32: 0u32, f33: 0u32, f34: 0u32, f35: 0u32, f36: 0u32, f37: 0u32, f38: 0u32, f39: 0u32, f40: 0u32, f41: 0u32, f42: 0u32, f43: 0u32, f44: 0u32, f45: 0u32, f46: 0u32, f47: 0u32, f48: 0u32, f49: 0u32, f50: 0u32, f51: 0u32, f52: 0u32, f53: 0u32, f54: 0u32, f55: 0u32, f56: 0u32, f57: 0u32, f58: 0u32, f59: 0u32, f60: 0u32, f61: 0u32, f62: 0u32, f63: 0u32, f64: 0u32, f65: 0u32, f66: 0u32, f67: 0u32, f68: 0u32, f69: 0u32, f70: 0u32, f71: 0u32, f72: 0u32, f73: 0u32, f74: 0u32, f75: 0u32, f76: 0u32, f77: 0u32, f78: 0u32, f79: 0u32, f80: 0u32, f81: 0u32, f82: 0u32, f83: 0u32, f84: 0u32, f85: 0u32, f86: 0u32, f87: 0u32, f88: 0u32, f89: 0u32, f90: 0u32, f91: 0u32, f92: 0u32, f93: 0u32, f94: 0u32, f95: 0u32, f96: 0u32, f97: 0u32, f98: 0u32, f99: 0u32, f100: 0u32, f101: 0u32, f102: 0u32, f103: 0u32, f104: 0u32, f105: 0u32, f106: 0u32, f107: 0u32, f108: 0u32, f109: 0u32, f110: 0u32, f111: 0u32, f112: 0u32, f113: 0u32, f114: 0u32, f115: 0u32, f116: 0u32, f117: 0u32, f118: 0u32, f119: 0u32, f120: 0u32, f121: 0u32, f122: 0u32, f123: 0u32, f124: 0u32, f125: 0u32, f126: 0u32, f127: 0u32, f128: 0u32, f129: 0u32, f130: 0u32, f131: 0u32, f132: 0u32, f133: 0u32, f134: 0u32, f135: 0u32, f136: 0u32, f137: 0u32, f138: 0u32, f139: 0u32, f140: 0u32, f141: 0u32, f142: 0u32, f143: 0u32, f144: 0u32, f145: 0u32, f146: 0u32, f147: 0u32, f148: 0u32, f149: 0u32, f150: 0u32, f151: 0u32, f152: 0u32, f153: 0u32, f154: 0u32, f155: 0u32, f156: 0u32, f157: 0u32, f158: 0u32, f159: 0u32, f160: 0u32, f161: 0u32, f162: 0u32, f163: 0u32, f164: 0u32, f165: 0u32, f166: 0u32, f167: 0u32, f168: 0u32, f169: 0u32, f170: 0u32, f171: 0u32, f172: 0u32, f173: 0u32, f174: 0u32, f175: 0u32, f176: 0u32, f177: 0u32, f178: 0u32, f179: 0u32, f180: 0u32, f181: 0u32, f182: 0u32, f183: 0u32, f184: 0u32, f185: 0u32, f186: 0u32, f187: 0u32, f188: 0u32, f189: 0u32, f190: 0u32, f191: 0u32, f192: 0u32, f193: 0u32, f194: 0u32, f195: 0u32, f196: 0u32, f197: 0u32, f198: 0u32, f199: 0u32);
    let (near, far): (Arc<AtomicU32>, Arc<AtomicU32>) = (counter(), counter());
    let _near: DerivedHandle<u32> = node!(|big.f150| {
        near.fetch_add(1, Ordering::SeqCst);
        *big.f150.get()
    });
    let _far: DerivedHandle<u32> = node!(|big.f3| {
        far.fetch_add(1, Ordering::SeqCst);
        *big.f3.get()
    });
    lithia::flush().await;
    big.f150.set(1);
    lithia::flush().await;
    assert_eq!((runs(&near), runs(&far)), (2, 1));
    assert_eq!(*big.f199.get(), 0);
}

/// The same of a body that emits them all: rustc's recursion limit bounds no node's outputs.
#[lithia::test]
async fn case_ch_any_number_of_emitted_outputs() {
    let seed: SourceHandle<u32> = node!(0u32);
    let big = node!(|seed| (f0, f1, f2, f3, f4, f5, f6, f7, f8, f9, f10, f11, f12, f13, f14, f15, f16, f17, f18, f19, f20, f21, f22, f23, f24, f25, f26, f27, f28, f29, f30, f31, f32, f33, f34, f35, f36, f37, f38, f39, f40, f41, f42, f43, f44, f45, f46, f47, f48, f49, f50, f51, f52, f53, f54, f55, f56, f57, f58, f59, f60, f61, f62, f63, f64, f65, f66, f67, f68, f69, f70, f71, f72, f73, f74, f75, f76, f77, f78, f79, f80, f81, f82, f83, f84, f85, f86, f87, f88, f89, f90, f91, f92, f93, f94, f95, f96, f97, f98, f99, f100, f101, f102, f103, f104, f105, f106, f107, f108, f109, f110, f111, f112, f113, f114, f115, f116, f117, f118, f119, f120, f121, f122, f123, f124, f125, f126, f127, f128, f129, f130, f131, f132, f133, f134, f135, f136, f137, f138, f139, f140, f141, f142, f143, f144, f145, f146, f147, f148, f149, f150, f151, f152, f153, f154, f155, f156, f157, f158, f159, f160, f161, f162, f163, f164, f165, f166, f167, f168, f169, f170, f171, f172, f173, f174, f175, f176, f177, f178, f179, f180, f181, f182, f183, f184, f185, f186, f187, f188, f189, f190, f191, f192, f193, f194, f195, f196, f197, f198, f199) { emit { f0: *seed.get(), f1: *seed.get() + 1, f2: *seed.get() + 2, f3: *seed.get() + 3, f4: *seed.get() + 4, f5: *seed.get() + 5, f6: *seed.get() + 6, f7: *seed.get() + 7, f8: *seed.get() + 8, f9: *seed.get() + 9, f10: *seed.get() + 10, f11: *seed.get() + 11, f12: *seed.get() + 12, f13: *seed.get() + 13, f14: *seed.get() + 14, f15: *seed.get() + 15, f16: *seed.get() + 16, f17: *seed.get() + 17, f18: *seed.get() + 18, f19: *seed.get() + 19, f20: *seed.get() + 20, f21: *seed.get() + 21, f22: *seed.get() + 22, f23: *seed.get() + 23, f24: *seed.get() + 24, f25: *seed.get() + 25, f26: *seed.get() + 26, f27: *seed.get() + 27, f28: *seed.get() + 28, f29: *seed.get() + 29, f30: *seed.get() + 30, f31: *seed.get() + 31, f32: *seed.get() + 32, f33: *seed.get() + 33, f34: *seed.get() + 34, f35: *seed.get() + 35, f36: *seed.get() + 36, f37: *seed.get() + 37, f38: *seed.get() + 38, f39: *seed.get() + 39, f40: *seed.get() + 40, f41: *seed.get() + 41, f42: *seed.get() + 42, f43: *seed.get() + 43, f44: *seed.get() + 44, f45: *seed.get() + 45, f46: *seed.get() + 46, f47: *seed.get() + 47, f48: *seed.get() + 48, f49: *seed.get() + 49, f50: *seed.get() + 50, f51: *seed.get() + 51, f52: *seed.get() + 52, f53: *seed.get() + 53, f54: *seed.get() + 54, f55: *seed.get() + 55, f56: *seed.get() + 56, f57: *seed.get() + 57, f58: *seed.get() + 58, f59: *seed.get() + 59, f60: *seed.get() + 60, f61: *seed.get() + 61, f62: *seed.get() + 62, f63: *seed.get() + 63, f64: *seed.get() + 64, f65: *seed.get() + 65, f66: *seed.get() + 66, f67: *seed.get() + 67, f68: *seed.get() + 68, f69: *seed.get() + 69, f70: *seed.get() + 70, f71: *seed.get() + 71, f72: *seed.get() + 72, f73: *seed.get() + 73, f74: *seed.get() + 74, f75: *seed.get() + 75, f76: *seed.get() + 76, f77: *seed.get() + 77, f78: *seed.get() + 78, f79: *seed.get() + 79, f80: *seed.get() + 80, f81: *seed.get() + 81, f82: *seed.get() + 82, f83: *seed.get() + 83, f84: *seed.get() + 84, f85: *seed.get() + 85, f86: *seed.get() + 86, f87: *seed.get() + 87, f88: *seed.get() + 88, f89: *seed.get() + 89, f90: *seed.get() + 90, f91: *seed.get() + 91, f92: *seed.get() + 92, f93: *seed.get() + 93, f94: *seed.get() + 94, f95: *seed.get() + 95, f96: *seed.get() + 96, f97: *seed.get() + 97, f98: *seed.get() + 98, f99: *seed.get() + 99, f100: *seed.get() + 100, f101: *seed.get() + 101, f102: *seed.get() + 102, f103: *seed.get() + 103, f104: *seed.get() + 104, f105: *seed.get() + 105, f106: *seed.get() + 106, f107: *seed.get() + 107, f108: *seed.get() + 108, f109: *seed.get() + 109, f110: *seed.get() + 110, f111: *seed.get() + 111, f112: *seed.get() + 112, f113: *seed.get() + 113, f114: *seed.get() + 114, f115: *seed.get() + 115, f116: *seed.get() + 116, f117: *seed.get() + 117, f118: *seed.get() + 118, f119: *seed.get() + 119, f120: *seed.get() + 120, f121: *seed.get() + 121, f122: *seed.get() + 122, f123: *seed.get() + 123, f124: *seed.get() + 124, f125: *seed.get() + 125, f126: *seed.get() + 126, f127: *seed.get() + 127, f128: *seed.get() + 128, f129: *seed.get() + 129, f130: *seed.get() + 130, f131: *seed.get() + 131, f132: *seed.get() + 132, f133: *seed.get() + 133, f134: *seed.get() + 134, f135: *seed.get() + 135, f136: *seed.get() + 136, f137: *seed.get() + 137, f138: *seed.get() + 138, f139: *seed.get() + 139, f140: *seed.get() + 140, f141: *seed.get() + 141, f142: *seed.get() + 142, f143: *seed.get() + 143, f144: *seed.get() + 144, f145: *seed.get() + 145, f146: *seed.get() + 146, f147: *seed.get() + 147, f148: *seed.get() + 148, f149: *seed.get() + 149, f150: *seed.get() + 150, f151: *seed.get() + 151, f152: *seed.get() + 152, f153: *seed.get() + 153, f154: *seed.get() + 154, f155: *seed.get() + 155, f156: *seed.get() + 156, f157: *seed.get() + 157, f158: *seed.get() + 158, f159: *seed.get() + 159, f160: *seed.get() + 160, f161: *seed.get() + 161, f162: *seed.get() + 162, f163: *seed.get() + 163, f164: *seed.get() + 164, f165: *seed.get() + 165, f166: *seed.get() + 166, f167: *seed.get() + 167, f168: *seed.get() + 168, f169: *seed.get() + 169, f170: *seed.get() + 170, f171: *seed.get() + 171, f172: *seed.get() + 172, f173: *seed.get() + 173, f174: *seed.get() + 174, f175: *seed.get() + 175, f176: *seed.get() + 176, f177: *seed.get() + 177, f178: *seed.get() + 178, f179: *seed.get() + 179, f180: *seed.get() + 180, f181: *seed.get() + 181, f182: *seed.get() + 182, f183: *seed.get() + 183, f184: *seed.get() + 184, f185: *seed.get() + 185, f186: *seed.get() + 186, f187: *seed.get() + 187, f188: *seed.get() + 188, f189: *seed.get() + 189, f190: *seed.get() + 190, f191: *seed.get() + 191, f192: *seed.get() + 192, f193: *seed.get() + 193, f194: *seed.get() + 194, f195: *seed.get() + 195, f196: *seed.get() + 196, f197: *seed.get() + 197, f198: *seed.get() + 198, f199: *seed.get() + 199 } });
    lithia::flush().await;
    assert_eq!((*big.f0.get(), *big.f150.get(), *big.f199.get()), (0, 150, 199));
    seed.set(1);
    lithia::flush().await;
    assert_eq!((*big.f0.get(), *big.f150.get(), *big.f199.get()), (1, 151, 200));
}
