// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Validation cases BZ to CH: outputs and fields (spec §3.7).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use lithia::{DerivedNode, Readable, SourceNode, Status, node};
use tokio::sync::{Notify, mpsc};

/// Counts the runs of a body.
fn counter() -> Arc<AtomicU32> {
    Arc::new(AtomicU32::new(0))
}

fn runs(counter: &Arc<AtomicU32>) -> u32 {
    counter.load(Ordering::SeqCst)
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

// Case BZ: a derived node's emit changes only the outputs it names; readers of outputs not emitted do
// not run, and a reader of two outputs sees each run whole.
#[lithia::test]
async fn case_bz_emit_changes_only_the_outputs_it_names() {
    let n: SourceNode<u32> = node!(1);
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
    let _low: DerivedNode<u32> = node!(|split.low| {
        low_runs.fetch_add(1, Ordering::SeqCst);
        *split.low.get()
    });
    let _high: DerivedNode<u32> = node!(|split.high| {
        high_runs.fetch_add(1, Ordering::SeqCst);
        *split.high.get()
    });
    let _pair: DerivedNode<()> = node!(|split.low, split.high| {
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
static GATE: LazyLock<Notify> = LazyLock::new(Notify::new);

// Case CA: a source node with outputs runs its body when it is created: emitted outputs start with their
// values, the others with init, and an async body leaves them pending until it emits.
#[lithia::test]
async fn case_ca_a_source_body_runs_at_creation() {
    let source = node!((a { init: 0u32 }, b { init: 7u32 }, c { init: 9u32 }) {
        emit { a: 3, b: 4 };
    });
    assert_eq!((*source.a.get(), *source.b.get(), *source.c.get()), (3, 4, 9));
    assert!(matches!(lithia::status(&source.a), Status::Ready));
    assert!(matches!(lithia::status(&source.c), Status::Pending)); // never emitted
    let later = node!((x { init: 1u32 }) async {
        GATE.notified().await;
        emit { x: 2 };
    });
    assert_eq!(*later.x.get(), 1);
    assert!(matches!(lithia::status(&later.x), Status::Pending));
    GATE.notify_one();
    lithia::test::settled(&later.x).await;
    assert_eq!(*later.x.get(), 2);
    assert!(matches!(lithia::status(&later.x), Status::Ready));
}

// Case CB: a source output is a source node; a write from outside never stops the body, and the body's
// next emit of that output replaces the written value; a write after creation replaces the creation run's emits.
#[lithia::test]
async fn case_cb_a_write_to_an_output_never_stops_the_body() {
    let (tx, mut rx): (mpsc::UnboundedSender<u32>, mpsc::UnboundedReceiver<u32>) = mpsc::unbounded_channel();
    let meter = node!((level { init: 0u32 }, peak { init: 0u32 }) async move {
        let mut top: u32 = 0;
        while let Some(v) = rx.recv().await {
            top = top.max(v);
            emit { level: v, peak: top };
        }
    });
    tx.send(4).unwrap();
    until(&meter.level, 4).await;
    assert_eq!((*meter.level.get(), *meter.peak.get()), (4, 4));
    meter.level.set(1); // written from outside: the body keeps running
    lithia::flush().await;
    assert_eq!((*meter.level.get(), *meter.peak.get()), (1, 4));
    let level: SourceNode<u32> = meter.level.clone(); // an output is a source node
    level.update(|v: &u32| v + 1);
    lithia::flush().await;
    assert_eq!(*meter.level.get(), 2);
    tx.send(6).unwrap(); // the body's next emit replaces the written value
    until(&meter.level, 6).await;
    assert_eq!((*meter.level.get(), *meter.peak.get()), (6, 6));
    let created = node!((x { init: 0u32 }) { emit { x: 1 } });
    created.x.set(5); // the creation run published before node! returned: the write replaces its emit
    lithia::flush().await;
    assert_eq!(*created.x.get(), 5);
}

/// A future for a field of Case CC.
async fn fetch(id: u32) -> u32 {
    id * 10
}

// Case CC: a node of fields: each field any node! form, a field naming the fields before it, and
// node!(node!(b: 5)) the same as node!(b: 5).
#[lithia::test]
async fn case_cc_fields_are_nodes_naming_the_fields_before_them() {
    let w: u32 = 100; // shadowed inside the fields by the field `w`
    let shared: SourceNode<u32> = node!(9);
    let rect = node!(
        w: 2u32,
        h: 3u32,
        area: node!(|w, h| *w.get() * *h.get()),
        loaded: node!(fetch(4), init = 0),
        given: shared.clone(),
    );
    assert_eq!(w, 100);
    lithia::test::settled(&rect.area).await;
    assert_eq!(*rect.area.get(), 6);
    rect.w.set(4);
    lithia::flush().await;
    assert_eq!(*rect.area.get(), 12);
    lithia::test::settled(&rect.loaded).await;
    assert_eq!(*rect.loaded.get(), 40);
    shared.set(10); // a field that is a node already is that node
    assert_eq!(*rect.given.get(), 10);
    let one = node!(node!(b: 5u32));
    assert_eq!(*one.b.get(), 5);
    one.b.set(6);
    assert_eq!(*one.b.get(), 6);
}

// Case CD: a dependency on an output reruns only when that output changes, and one on the node only when
// its own value does; `as` renames an output for the body.
#[lithia::test]
async fn case_cd_a_dependency_on_an_output_reads_that_output_alone() {
    let n: SourceNode<u32> = node!(1);
    let b = node!(|n| (parity, whole) {
        emit { parity: *n.get() % 2, whole: *n.get() };
        *n.get() * 10
    });
    let (direct, renamed): (Arc<AtomicU32>, Arc<AtomicU32>) = (counter(), counter());
    let x: DerivedNode<u32> = node!(|b.parity| {
        direct.fetch_add(1, Ordering::SeqCst);
        *b.parity.get()
    });
    let y: DerivedNode<u32> = node!(|b.parity as odd| {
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
    assert_eq!((*x.get(), *y.get(), *b.get()), (0, 1, 40));
    let hundreds = node!(|n| (exact) {
        emit { exact: *n.get() };
        *n.get() / 100
    });
    let whole: Arc<AtomicU32> = counter();
    let _z: DerivedNode<u32> = node!(|hundreds| {
        whole.fetch_add(1, Ordering::SeqCst);
        *hundreds.get()
    });
    lithia::flush().await;
    n.set(5); // only the output changes: a dependency on the node itself does not rerun
    lithia::flush().await;
    assert_eq!((runs(&whole), *hundreds.exact.get()), (1, 5));
    n.set(500);
    lithia::flush().await;
    assert_eq!(runs(&whole), 2);
}

// Case CE: a node given as the value of node! is that node; in parentheses it is held as a value.
#[lithia::test]
async fn case_ce_a_node_given_as_the_value_is_that_node() {
    let a: SourceNode<u32> = node!(1);
    let same: SourceNode<u32> = node!(a.clone());
    same.set(5);
    assert_eq!(*a.get(), 5);
    let held: SourceNode<SourceNode<u32>> = node!((a.clone()));
    assert_eq!(*held.get().get(), 5);
    let d: DerivedNode<u32> = node!(|a| *a.get() + 1);
    let also: DerivedNode<u32> = node!(d.clone());
    a.set(7);
    lithia::flush().await;
    assert_eq!((*d.get(), *also.get()), (8, 8));
}

/// The struct a body of Case CF returns.
#[derive(Clone, Debug, Default, PartialEq)]
struct Point {
    x: u32,
    y: u32,
}

// Case CF: `|x| name { … }` declares an output with a body; a struct literal is returned in parentheses.
// The refused form is in tests/ui.
#[lithia::test]
async fn case_cf_a_name_and_a_block_declare_an_output() {
    let n: SourceNode<u32> = node!(1);
    let next = node!(|n| following { emit { following: *n.get() + 1 } });
    let point: DerivedNode<Point> = node!(|n| (Point { x: *n.get(), y: 0 }));
    lithia::flush().await;
    assert_eq!(*next.following.get(), 2);
    assert_eq!(*point.get(), Point { x: 1, y: 0 });
}

// Case CG: an output is pending with init, or its type's default, until first emitted a different value,
// unless a top-level emit makes it never pending; outputs share their node's failure, emitted or not.
#[lithia::test]
async fn case_cg_an_output_is_pending_until_first_emitted() {
    let n: SourceNode<u32> = node!(0);
    let g = node!(|n| (always, sometimes { init: 7u32 }, defaulted) {
        let v: u32 = *n.get();
        emit { always: v };
        if v > 1 {
            emit { sometimes: v, defaulted: v };
        }
        assert!(v != 5, "five");
    });
    lithia::flush().await;
    assert!(matches!(lithia::status(&g.always), Status::Ready));
    assert_eq!(*g.always.get(), 0);
    assert!(matches!(lithia::status(&g.sometimes), Status::Pending));
    assert_eq!((*g.sometimes.get(), *g.defaulted.get()), (7, 0));
    n.set(5); // the body panics: every output fails with it, emitted or not
    lithia::flush().await;
    for status in [lithia::status(&g.always), lithia::status(&g.sometimes), lithia::status(&g.defaulted)] {
        assert!(matches!(status, Status::Failed(_)));
    }
    n.set(7); // `sometimes` is emitted its init: equal, so still pending
    lithia::flush().await;
    assert!(matches!(lithia::status(&g.sometimes), Status::Pending));
    assert!(matches!(lithia::status(&g.defaulted), Status::Ready));
    n.set(2);
    lithia::flush().await;
    assert!(matches!(lithia::status(&g.sometimes), Status::Ready));
    assert_eq!((*g.sometimes.get(), *g.defaulted.get()), (2, 2));
}

// Case CH: a node of 200 outputs: a write of one runs only that output's readers.
#[lithia::test]
async fn case_ch_any_number_of_outputs() {
    let big = node!(f0: 0u32, f1: 0u32, f2: 0u32, f3: 0u32, f4: 0u32, f5: 0u32, f6: 0u32, f7: 0u32, f8: 0u32, f9: 0u32, f10: 0u32, f11: 0u32, f12: 0u32, f13: 0u32, f14: 0u32, f15: 0u32, f16: 0u32, f17: 0u32, f18: 0u32, f19: 0u32, f20: 0u32, f21: 0u32, f22: 0u32, f23: 0u32, f24: 0u32, f25: 0u32, f26: 0u32, f27: 0u32, f28: 0u32, f29: 0u32, f30: 0u32, f31: 0u32, f32: 0u32, f33: 0u32, f34: 0u32, f35: 0u32, f36: 0u32, f37: 0u32, f38: 0u32, f39: 0u32, f40: 0u32, f41: 0u32, f42: 0u32, f43: 0u32, f44: 0u32, f45: 0u32, f46: 0u32, f47: 0u32, f48: 0u32, f49: 0u32, f50: 0u32, f51: 0u32, f52: 0u32, f53: 0u32, f54: 0u32, f55: 0u32, f56: 0u32, f57: 0u32, f58: 0u32, f59: 0u32, f60: 0u32, f61: 0u32, f62: 0u32, f63: 0u32, f64: 0u32, f65: 0u32, f66: 0u32, f67: 0u32, f68: 0u32, f69: 0u32, f70: 0u32, f71: 0u32, f72: 0u32, f73: 0u32, f74: 0u32, f75: 0u32, f76: 0u32, f77: 0u32, f78: 0u32, f79: 0u32, f80: 0u32, f81: 0u32, f82: 0u32, f83: 0u32, f84: 0u32, f85: 0u32, f86: 0u32, f87: 0u32, f88: 0u32, f89: 0u32, f90: 0u32, f91: 0u32, f92: 0u32, f93: 0u32, f94: 0u32, f95: 0u32, f96: 0u32, f97: 0u32, f98: 0u32, f99: 0u32, f100: 0u32, f101: 0u32, f102: 0u32, f103: 0u32, f104: 0u32, f105: 0u32, f106: 0u32, f107: 0u32, f108: 0u32, f109: 0u32, f110: 0u32, f111: 0u32, f112: 0u32, f113: 0u32, f114: 0u32, f115: 0u32, f116: 0u32, f117: 0u32, f118: 0u32, f119: 0u32, f120: 0u32, f121: 0u32, f122: 0u32, f123: 0u32, f124: 0u32, f125: 0u32, f126: 0u32, f127: 0u32, f128: 0u32, f129: 0u32, f130: 0u32, f131: 0u32, f132: 0u32, f133: 0u32, f134: 0u32, f135: 0u32, f136: 0u32, f137: 0u32, f138: 0u32, f139: 0u32, f140: 0u32, f141: 0u32, f142: 0u32, f143: 0u32, f144: 0u32, f145: 0u32, f146: 0u32, f147: 0u32, f148: 0u32, f149: 0u32, f150: 0u32, f151: 0u32, f152: 0u32, f153: 0u32, f154: 0u32, f155: 0u32, f156: 0u32, f157: 0u32, f158: 0u32, f159: 0u32, f160: 0u32, f161: 0u32, f162: 0u32, f163: 0u32, f164: 0u32, f165: 0u32, f166: 0u32, f167: 0u32, f168: 0u32, f169: 0u32, f170: 0u32, f171: 0u32, f172: 0u32, f173: 0u32, f174: 0u32, f175: 0u32, f176: 0u32, f177: 0u32, f178: 0u32, f179: 0u32, f180: 0u32, f181: 0u32, f182: 0u32, f183: 0u32, f184: 0u32, f185: 0u32, f186: 0u32, f187: 0u32, f188: 0u32, f189: 0u32, f190: 0u32, f191: 0u32, f192: 0u32, f193: 0u32, f194: 0u32, f195: 0u32, f196: 0u32, f197: 0u32, f198: 0u32, f199: 0u32);
    let (near, far): (Arc<AtomicU32>, Arc<AtomicU32>) = (counter(), counter());
    let _near: DerivedNode<u32> = node!(|big.f150| {
        near.fetch_add(1, Ordering::SeqCst);
        *big.f150.get()
    });
    let _far: DerivedNode<u32> = node!(|big.f3| {
        far.fetch_add(1, Ordering::SeqCst);
        *big.f3.get()
    });
    lithia::flush().await;
    big.f150.set(1);
    lithia::flush().await;
    assert_eq!((runs(&near), runs(&far)), (2, 1));
    assert_eq!(*big.f199.get(), 0);
}
