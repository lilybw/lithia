// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a keyed node awaits as its maker makes it again: a load given again counts as handed over by the newer run, one
//! given no more as by the run before, and what came from outside stays as it does on an output (spec §4.7, §8).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use lithia::{Metadata, SourceHandle, State, node};
use lithia_test::events::{events, reported};
use tokio::sync::{AcquireError, Semaphore, SemaphorePermit};
use tracing::Level;

/// `value`, once `gate` lets it.
async fn gated<T>(gate: Arc<Semaphore>, value: T) -> T {
    let _permit: Result<SemaphorePermit<'_>, AcquireError> = gate.acquire().await;
    value
}

async fn there(value: u32) -> u32 {
    value
}

/// How often a maker has ended a run, and what it made last.
type Made<Nodes> = Arc<(AtomicU32, std::sync::Mutex<Option<Nodes>>)>;

/// Keeps what a maker made, as the last act of its run.
fn keep<Nodes>(made: &Made<Nodes>, nodes: Nodes) {
    *made.1.lock().unwrap() = Some(nodes);
    made.0.fetch_add(1, Ordering::SeqCst);
}

/// What the maker made, once it has run `runs` times.
async fn made_after<Nodes: Clone>(made: &Made<Nodes>, runs: u32) -> Nodes {
    lithia_test::until(|| made.0.load(Ordering::SeqCst) == runs).await;
    lithia::flush().await;
    made.1.lock().unwrap().clone().expect("what a maker made")
}

/// Handles to `c` and `d`, the outputs whose loads these tests look at, and the node's own identity.
type OutputsMade = (SourceHandle<u32>, SourceHandle<u32>, lithia::NodeId);

/// What `$block`, a keyed node's whose outputs are `b`, `c` and `d`, leaves in `c` and `d` where its maker ran again before
/// the gate that `$gate` names opened; `$read` is what the maker reads.
macro_rules! left_by {
    (|$read:ident, $gate:ident| $block:block) => {{
        let source: SourceHandle<u32> = node!(1);
        let opened: Arc<Semaphore> = Arc::new(Semaphore::new(0));
        let gate: Arc<Semaphore> = opened.clone();
        let made: Made<OutputsMade> = Made::default();
        let kept: Made<OutputsMade> = made.clone();
        let _maker = node!(|source| {
            let $read: u32 = *source.get();
            let $gate: Arc<Semaphore> = gate.clone();
            let store = node!((b: u32 { init: 0 }, c: u32 { init: 0 }, d: u32 { init: 0 }) $block, { key: 1u8 });
            keep(kept, (store.c.clone(), store.d.clone(), store.node.id()));
        });
        let (c, d, id): OutputsMade = made_after(&made, 1).await;
        source.set(2);
        assert_eq!(made_after(&made, 2).await.2, id, "the maker made another node");
        opened.add_permits(1);
        lithia_test::until(|| *c.get() == 70).await;
        lithia::flush().await;
        *d.get()
    }};
}

/// What the code of a load given again emits elsewhere lands, though the block writes its node's own value beside it.
#[lithia::test]
async fn the_code_of_a_load_given_again_emits_elsewhere_beside_another_value() {
    let left: u32 = left_by!(|read, gate| {
        emit {
            c: async move {
                let loaded: u32 = gated(gate, 70).await;
                emit { d: loaded + 1 };
                loaded
            },
        };
        read
    });
    assert_eq!(left, 71);
}

/// So it does beside `()`, which a node without a value of its own is given at each run of its maker.
#[lithia::test]
async fn the_code_of_a_load_given_again_emits_elsewhere_from_a_node_without_a_value() {
    let source: SourceHandle<u32> = node!(1);
    let opened: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    let gate: Arc<Semaphore> = opened.clone();
    let made: Made<OutputsMade> = Made::default();
    let kept: Made<OutputsMade> = made.clone();
    let _maker = node!(|source| {
        let read: u32 = *source.get();
        let gate: Arc<Semaphore> = gate.clone();
        let store = node!(
            (c: u32 { init: 0 }, d: u32 { init: 0 }) {
                let _read: u32 = read;
                emit {
                    c: async move {
                        let loaded: u32 = gated(gate, 70).await;
                        emit { d: loaded + 1 };
                        loaded
                    }
                };
            },
            { key: 1u8 }
        );
        keep(kept, (store.c.clone(), store.d.clone(), store.node.id()));
        read
    });
    let (c, d, id): OutputsMade = made_after(&made, 1).await;
    for runs in 2..5 {
        source.set(runs);
        assert_eq!(made_after(&made, runs).await.2, id);
    }
    opened.add_permits(1);
    lithia_test::until(|| *c.get() == 70).await;
    lithia_test::until(|| *d.get() == 71).await;
}

/// A load that the block gives no more goes on for its output, but what its code emits elsewhere is the write of an earlier
/// run, whether or not the block starts another load or writes its node.
#[lithia::test]
async fn the_code_of_a_load_given_no_more_emits_nothing_elsewhere() {
    let beside_nothing: u32 = left_by!(|read, gate| {
        if read == 1 {
            emit {
                c: async move {
                    let loaded: u32 = gated(gate, 70).await;
                    emit { d: 71 };
                    loaded
                },
            };
        }
    });
    let beside_the_same_load: u32 = left_by!(|read, gate| {
        emit { b: there(1) };
        if read == 1 {
            emit {
                c: async move {
                    let loaded: u32 = gated(gate, 70).await;
                    emit { d: 71 };
                    loaded
                },
            };
        }
    });
    let beside_another_load: u32 = left_by!(|read, gate| {
        emit { b: there(read) };
        if read == 1 {
            emit {
                c: async move {
                    let loaded: u32 = gated(gate, 70).await;
                    emit { d: 71 };
                    loaded
                },
            };
        }
    });
    let beside_a_value: u32 = left_by!(|read, gate| {
        if read == 1 {
            emit {
                c: async move {
                    let loaded: u32 = gated(gate, 70).await;
                    emit { d: 71 };
                    loaded
                },
            };
        }
        5
    });
    let beside_another_value: u32 = left_by!(|read, gate| {
        if read == 1 {
            emit {
                c: async move {
                    let loaded: u32 = gated(gate, 70).await;
                    emit { d: 71 };
                    loaded
                },
            };
        }
        read
    });
    let left: [u32; 5] =
        [beside_nothing, beside_the_same_load, beside_another_load, beside_a_value, beside_another_value];
    assert_eq!(left, [0; 5]);
}

/// A load that the code of one given again handed over is that run's too: what its own code emits elsewhere lands.
#[lithia::test]
async fn a_load_handed_over_by_the_code_of_one_given_again_emits_elsewhere() {
    let source: SourceHandle<u32> = node!(1);
    let opened: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    let gate: Arc<Semaphore> = opened.clone();
    let made: Made<(SourceHandle<u32>, SourceHandle<u32>)> = Made::default();
    let kept: Made<(SourceHandle<u32>, SourceHandle<u32>)> = made.clone();
    let _maker = node!(|source| {
        let read: u32 = *source.get();
        let gate: Arc<Semaphore> = gate.clone();
        let store = node!(
            (c: u32 { init: 0 }, d: u32 { init: 0 }, e: u32 { init: 0 }) {
                emit {
                    c: async move {
                        emit {
                            d: async move {
                                let loaded: u32 = gated(gate, 70).await;
                                emit { e: loaded + 1 };
                                loaded
                            }
                        };
                        1
                    }
                };
                read
            },
            { key: 1u8 }
        );
        keep(kept, (store.d.clone(), store.e.clone()));
    });
    let (d, e): (SourceHandle<u32>, SourceHandle<u32>) = made_after(&made, 1).await;
    source.set(2);
    made_after(&made, 2).await;
    opened.add_permits(1);
    lithia_test::until(|| *d.get() == 70).await;
    lithia_test::until(|| *e.get() == 71).await;
}

/// What a node and an output of it show as their maker has run again, and once the loads from outside have landed, where
/// each was written, or given a load, from outside in between: the node first, then its output.
macro_rules! after_a_write_from_outside {
    ($write:ident, |$read:ident| $made:expr) => {{
        let source: SourceHandle<u32> = node!(1);
        let made: Made<(SourceHandle<u32>, SourceHandle<u32>)> = Made::default();
        let kept: Made<(SourceHandle<u32>, SourceHandle<u32>)> = made.clone();
        let _maker = node!(|source| {
            let $read: u32 = *source.get();
            let store = $made;
            keep(kept, (store.node.handle().clone(), store.b.clone()));
            $read
        });
        let nodes: (SourceHandle<u32>, SourceHandle<u32>) = made_after(&made, 1).await;
        lithia::testing::settled(&nodes.0).await;
        lithia::testing::settled(&nodes.1).await;
        let opened: Arc<Semaphore> = Arc::new(Semaphore::new(0));
        $write(&nodes.0, &opened);
        $write(&nodes.1, &opened);
        source.set(2);
        let again: (SourceHandle<u32>, SourceHandle<u32>) = made_after(&made, 2).await;
        assert_eq!((again.0.id(), again.1.id()), (nodes.0.id(), nodes.1.id()), "the maker made another node");
        opened.add_permits(2);
        let mut shown: [(u32, State); 2] = [(0, State::Pending); 2];
        for (shown, node) in shown.iter_mut().zip([&nodes.0, &nodes.1]) {
            lithia::testing::settled(node).await;
            *shown = (*node.get(), *node.state().get());
        }
        shown
    }};
}

fn set(node: &SourceHandle<u32>, _: &Arc<Semaphore>) {
    node.set(90);
}

fn load(node: &SourceHandle<u32>, opened: &Arc<Semaphore>) {
    node.load(gated(opened.clone(), 90));
}

/// One row for `$made`: whether what came from outside is still there, after a `set` and after a `load`, on the node and on
/// its output alike.
macro_rules! stays {
    ($stays:expr, |$read:ident| $made:expr) => {{
        let after_a_set: [(u32, State); 2] = after_a_write_from_outside!(set, |$read| $made);
        let after_a_load: [(u32, State); 2] = after_a_write_from_outside!(load, |$read| $made);
        let expected: [(u32, State); 2] = if $stays { [(90, State::Ready); 2] } else { [(2, State::Ready); 2] };
        assert_eq!((after_a_set, after_a_load), (expected, expected), "{}", stringify!($made));
    }};
}

/// What came from outside stays, on a node as on its output, as the block gives it what it did last.
#[lithia::test]
async fn a_write_from_outside_stays_as_the_block_gives_the_same() {
    stays!(true, |read| node!((b: u32) { let _read: u32 = read; emit { b: 1 }; 1u32 }, { key: 1u8 }));
    stays!(true, |read| {
        node!(
            (b: u32 { init: 0 }) { let _read: u32 = read; emit { b: there(1), node: there(1) }; },
            { key: 1u8, init: 0u32 }
        )
    });
}

/// So it does as the block gives it nothing, whatever else that starts.
#[lithia::test]
async fn a_write_from_outside_stays_as_the_block_gives_nothing() {
    stays!(true, |read| {
        node!(
            (b: u32 { init: 0 }) { if read == 1 { emit { b: there(1), node: there(1) }; } },
            { key: 1u8, init: 0u32 }
        )
    });
    stays!(true, |read| {
        node!(
            (b: u32 { init: 0 }, c: u32 { init: 0 }) {
                emit { c: there(read) };
                if read == 1 {
                    emit { b: 1, node: 1 };
                }
            },
            { key: 1u8, init: 0u32 }
        )
    });
}

/// An async block is no other: until it gives a node something, what came from outside goes on.
#[lithia::test]
async fn a_write_from_outside_stays_as_an_async_block_gives_nothing() {
    stays!(true, |read| {
        node!(
            (b: u32 { init: 0 }, c: u32 { init: 0 }) async move { emit { c: read }; if read == 0 { emit { b: 1, node: 1 }; } },
            { key: 1u8, init: 0u32 }
        )
    });
    stays!(true, |read| {
        node!(
            (b: u32 { init: 0 }) async move { if read == 1 { emit { b: there(1), node: there(1) }; } },
            { key: 1u8, init: 0u32 }
        )
    });
}

/// It ends as the block gives the node something else.
#[lithia::test]
async fn a_write_from_outside_ends_as_the_block_gives_another() {
    stays!(false, |read| node!((b: u32) { emit { b: read }; read }, { key: 1u8 }));
    stays!(false, |read| {
        node!((b: u32 { init: 0 }) { emit { b: there(read), node: there(read) }; }, { key: 1u8, init: 0u32 })
    });
    stays!(false, |read| {
        node!((b: u32 { init: 0 }) async move { emit { b: read, node: read }; }, { key: 1u8, init: 0u32 })
    });
    stays!(false, |read| {
        node!(
            (b: u32 { no_equals }) { let _read: u32 = read; emit { b: 2, node: 2 }; },
            { key: 1u8, no_equals }
        )
    });
}

/// A load from outside that comes while the block's loads are compared with those before is the later write: it stays,
/// though the block gives the node no more the load that it held until then.
#[lithia::test]
async fn a_load_from_outside_beside_the_comparison_of_loads_stays() {
    /// What a load is made of: compared once `reached` is there to say so, which waits for `goes_on`.
    #[derive(Clone)]
    struct Compared(Arc<std::sync::OnceLock<()>>, Arc<AtomicBool>, Arc<AtomicBool>);

    impl PartialEq for Compared {
        fn eq(&self, _: &Compared) -> bool {
            if self.0.get().is_some() {
                self.1.store(true, Ordering::SeqCst);
                while !self.2.load(Ordering::SeqCst) {
                    std::thread::yield_now();
                }
            }
            true
        }
    }

    async fn made_of(_: Compared) -> u32 {
        3
    }

    let compared: Compared = Compared(Arc::default(), Arc::default(), Arc::default());
    let Compared(waits, reached, goes_on): Compared = compared.clone();
    let source: SourceHandle<u32> = node!(1);
    let never: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    let made: Made<SourceHandle<u32>> = Made::default();
    let kept: Made<SourceHandle<u32>> = made.clone();
    let _maker = node!(|source| {
        let read: u32 = *source.get();
        let (compared, never): (Compared, Arc<Semaphore>) = (compared.clone(), never.clone());
        let store = node!(
            (b: u32 { init: 0 }) {
                emit { b: made_of(compared.clone()) };
                if read == 1 {
                    emit { node: gated(never, 1) };
                }
            },
            { key: 1u8, init: 0u32 }
        );
        keep(kept, store.node.handle().clone());
    });
    let own: SourceHandle<u32> = made_after(&made, 1).await;
    waits.set(()).unwrap();
    let opened: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    let writer: std::thread::JoinHandle<()> = {
        let (own, gate, runtime): (SourceHandle<u32>, Arc<Semaphore>, tokio::runtime::Handle) =
            (own.clone(), opened.clone(), tokio::runtime::Handle::current());
        std::thread::spawn(move || {
            while !reached.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            let _entered: tokio::runtime::EnterGuard<'_> = runtime.enter();
            own.load(gated(gate, 42));
            goes_on.store(true, Ordering::SeqCst);
        })
    };
    source.set(2);
    made_after(&made, 2).await;
    writer.join().unwrap();
    opened.add_permits(1);
    lithia::testing::settled(&own).await;
    assert_eq!((*own.get(), *own.state().get()), (42, State::Ready));
}

/// An output disposed of while its keyed host's block runs again takes no load the block gives it: neither `flush` nor
/// `settled` waits for what nothing shows any more.
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn an_output_disposed_of_beside_its_hosts_refresh_is_waited_for_by_nothing() {
    macro_rules! ends {
        ($case:literal, |$v:ident, $within:ident| $made:expr) => {{
            let source: SourceHandle<u32> = node!(1);
            // Whether the block is to wait, and whether it does.
            let parked: Arc<(AtomicBool, AtomicBool)> = Arc::default();
            let made: Made<(SourceHandle<u32>, SourceHandle<u32>)> = Made::default();
            let (kept, parking): (Made<(SourceHandle<u32>, SourceHandle<u32>)>, Arc<(AtomicBool, AtomicBool)>) =
                (made.clone(), parked.clone());
            let maker = node!(|source| {
                let $v: u32 = *source.get();
                let $within = || {
                    if parking.0.load(Ordering::SeqCst) {
                        parking.1.store(true, Ordering::SeqCst);
                        while parking.0.load(Ordering::SeqCst) {
                            std::thread::yield_now();
                        }
                    }
                };
                let store = $made;
                keep(kept, (store.b.clone(), store.c.clone()));
            });
            let (b, c): (SourceHandle<u32>, SourceHandle<u32>) = made_after(&made, 1).await;
            lithia_test::until(|| *b.state().get() == State::Ready && *c.state().get() == State::Ready).await;
            parked.0.store(true, Ordering::SeqCst);
            source.set(2);
            lithia_test::until(|| parked.1.load(Ordering::SeqCst)).await;
            lithia::dispose(&c);
            parked.0.store(false, Ordering::SeqCst);
            let all_end = async {
                lithia::flush().await;
                lithia::testing::settled(&maker).await;
                lithia::testing::settled(&b).await;
            };
            let ended: bool = tokio::time::timeout(std::time::Duration::from_secs(10), all_end).await.is_ok();
            assert!(ended, "{}: c is {:?}", $case, *c.state().get());
            assert_eq!((*b.get(), *c.state().get()), (2, State::Ready), "{}", $case);
        }};
    }
    ends!("another load for c", |v, parks| node!(
        (b { init: 0 }, c { init: 0, disposed: lithia::disposed::MASK }) {
            parks();
            emit { b: there(v) };
            emit { c: there(v + 1) };
        },
        { key: 1u8 }
    ));
    ends!("a value for c", |v, parks| node!(
        (b { init: 0 }, c { disposed: lithia::disposed::MASK }) {
            parks();
            emit { b: there(v) };
            emit { c: v };
        },
        { key: 1u8 }
    ));
    ends!("the same load for c", |v, parks| node!(
        (b { init: 0 }, c { init: 0, disposed: lithia::disposed::MASK }) {
            parks();
            emit { b: there(v) };
            emit { c: there(7) };
        },
        { key: 1u8 }
    ));
    ends!("the short form", |v, parks| node!(
        b: {
            parks();
            there(v)
        } { init: 0 },
        c: there(v + 1) { init: 0, disposed: lithia::disposed::MASK },
        { key: 1u8 }
    ));
}

/// What a keyed host-node's block returns is read as the expression it is, as in a block without a key.
#[lithia::test]
async fn a_returned_match_or_block_goes_on_as_an_expression() {
    let source: SourceHandle<u32> = node!(1);
    let maker = node!(|source| {
        let read: u32 = *source.get();
        let matched = node!(
            (c: u32) {
                emit { c: read };
                return match read { 1 => 5u32, _ => 0 } + 2;
            },
            { key: 1u8 }
        );
        let block = node!(
            (c: u32) {
                emit { c: read };
                if read == 2 {
                    return { read } + 20;
                }
                return { read } + 2;
            },
            { key: 1u8 }
        );
        Some((matched.node.handle().clone(), block.node.handle().clone()))
    });
    lithia::flush().await;
    let (matched, block): (SourceHandle<u32>, SourceHandle<u32>) = (*maker.get()).clone().expect("what the maker made");
    assert_eq!((*matched.get(), *block.get()), (7, 3));
    source.set(2);
    lithia::flush().await;
    assert_eq!((*matched.get(), *block.get()), (2, 22));
}

/// What a run of a keyed node's block gives, or what comes from elsewhere between two of them.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    GivesALoad,
    /// As much as the `init` of what it is given to.
    GivesZero,
    GivesNothing,
    /// The gate that the block's loads wait for opens, for good.
    GateOpens,
    /// The node at this place is set to 9 from outside.
    IsSet(usize),
    /// The node at this place is given a load from outside, of 9, which lands at the end.
    IsGivenALoad(usize),
}

/// The places of a keyed node's outputs and of the node itself among what `given_run_by_run` checks.
const B: usize = 0;
const C: usize = 1;
const D: usize = 2;
const OWN: usize = 3;

/// For each row, what `$block`, of a node with the outputs `b`, `c` and `d` and `$options`, leaves in these and in the node,
/// and how often its loads started, which they count in `$starts` before they wait for `$gate`; `$gives` is what the run gives.
macro_rules! given_run_by_run {
    (|$gives:ident, $gate:ident, $starts:ident| $block:block, $options:tt, $($steps:expr => $left:expr),+ $(,)?) => {{
        let rows: Vec<(Vec<Step>, ([u32; 4], u32))> = vec![$(($steps.to_vec(), $left)),+];
        for (steps, left) in rows {
            let source: SourceHandle<usize> = node!(0usize);
            let (opened, opened_outside): (Arc<Semaphore>, Arc<Semaphore>) =
                (Arc::new(Semaphore::new(0)), Arc::new(Semaphore::new(0)));
            let started: Arc<AtomicU32> = Arc::default();
            let made: Made<[SourceHandle<u32>; 4]> = Made::default();
            let (kept, gate, starts, given): (Made<[SourceHandle<u32>; 4]>, Arc<Semaphore>, Arc<AtomicU32>, Vec<Step>) =
                (made.clone(), opened.clone(), started.clone(), steps.clone());
            let _maker = node!(|source| {
                let $gives: Step = given[*source.get()];
                let ($gate, $starts): (Arc<Semaphore>, Arc<AtomicU32>) = (gate.clone(), starts.clone());
                let store = node!(
                    (b: u32 { init: 0 }, c: u32 { init: 0 }, d: u32 { init: 0 }) $block,
                    $options
                );
                keep(kept, [store.b.clone(), store.c.clone(), store.d.clone(), store.node.handle().clone()]);
            });
            let nodes: [SourceHandle<u32>; 4] = made_after(&made, 1).await;
            let mut runs: u32 = 1;
            for (at, step) in steps.iter().enumerate().skip(1) {
                match step {
                    Step::GivesALoad | Step::GivesZero | Step::GivesNothing => {
                        source.set(at);
                        runs += 1;
                        assert_eq!(made_after(&made, runs).await[C].id(), nodes[C].id(), "the maker made another node");
                    }
                    Step::GateOpens => {
                        opened.add_permits(1);
                        all_settled(&nodes).await;
                    }
                    Step::IsSet(place) => nodes[*place].set(9),
                    Step::IsGivenALoad(place) => nodes[*place].load(gated(opened_outside.clone(), 9)),
                }
            }
            opened.add_permits(1);
            opened_outside.add_permits(1);
            all_settled(&nodes).await;
            let shown: [u32; 4] = std::array::from_fn(|place: usize| *nodes[place].get());
            assert_eq!((shown, started.load(Ordering::SeqCst)), left, "{steps:?}");
        }
    }};
}

/// Waits until none of `nodes` awaits anything, what one's load gave another included.
async fn all_settled(nodes: &[SourceHandle<u32>; 4]) {
    for _ in 0..2 {
        for node in nodes {
            lithia::testing::settled(node).await;
        }
        lithia::flush().await;
    }
}

/// What a run of the block gives a node is compared with what the run just before it gave that node: the same changes
/// nothing, and what comes from outside stays; after a run that gave it nothing, it is given anew (spec §4.7).
#[lithia::test]
async fn a_block_gives_a_node_anew_what_the_run_before_did_not() {
    use Step::{GateOpens, GivesALoad, GivesNothing, GivesZero, IsGivenALoad, IsSet};
    // An output, by a load whose code emits to another.
    given_run_by_run!(
        |gives, gate, starts| {
            if gives == GivesALoad {
                emit {
                    c: async move {
                        starts.fetch_add(1, Ordering::SeqCst);
                        let loaded: u32 = gated(gate, 70).await;
                        emit { d: loaded + 1 };
                        loaded
                    }
                };
            }
            if gives == GivesZero {
                emit { c: 0 };
            }
            0u32
        },
        { key: 1u8 },
        [GivesALoad, GivesALoad, GateOpens, GivesALoad] => ([0, 70, 71, 0], 1),
        [GivesALoad, GivesNothing, GateOpens] => ([0, 70, 0, 0], 1),
        [GivesALoad, GivesNothing, GivesALoad] => ([0, 70, 71, 0], 2),
        [GivesALoad, GivesNothing, GateOpens, GivesALoad] => ([0, 70, 71, 0], 2),
        [GivesALoad, GateOpens, GivesNothing, GivesALoad] => ([0, 70, 71, 0], 2),
        [GivesALoad, GateOpens, IsSet(C), GivesALoad] => ([0, 9, 71, 0], 1),
        [GivesALoad, GateOpens, IsGivenALoad(C), GivesALoad] => ([0, 9, 71, 0], 1),
        [GivesALoad, GateOpens, GivesNothing, IsSet(C), GivesNothing] => ([0, 9, 71, 0], 1),
        [GivesALoad, GateOpens, GivesNothing, IsSet(C), GivesALoad] => ([0, 70, 71, 0], 2),
        [GivesALoad, GateOpens, GivesNothing, IsGivenALoad(C), GivesALoad] => ([0, 70, 71, 0], 2),
        [GivesALoad, GateOpens, GivesNothing, IsSet(D), GivesALoad] => ([0, 70, 71, 0], 2),
        [GivesALoad, GateOpens, GivesNothing, IsGivenALoad(D), GivesALoad] => ([0, 70, 71, 0], 2),
        [GivesZero, IsSet(C), GivesZero] => ([0, 9, 0, 0], 0),
        [GivesZero, GivesNothing, IsSet(C), GivesZero] => ([0; 4], 0),
        [GivesNothing, IsSet(C), GivesZero] => ([0; 4], 0),
    );
    // The node itself is no other, but that its load ends with a run that gives it nothing.
    given_run_by_run!(
        |gives, gate, starts| {
            if gives == GivesALoad {
                emit {
                    node: async move {
                        starts.fetch_add(1, Ordering::SeqCst);
                        let loaded: u32 = gated(gate, 70).await;
                        emit { d: loaded + 1 };
                        loaded
                    }
                };
            }
            if gives == GivesZero {
                emit { node: 0 };
            }
        },
        { key: 1u8, init: 0u32 },
        [GivesALoad, GivesALoad, GateOpens, GivesALoad] => ([0, 0, 71, 70], 1),
        [GivesALoad, GivesNothing, GateOpens] => ([0; 4], 1),
        [GivesALoad, GivesNothing, GivesALoad] => ([0, 0, 71, 70], 2),
        [GivesALoad, GivesNothing, GateOpens, GivesALoad] => ([0, 0, 71, 70], 2),
        [GivesALoad, GateOpens, GivesNothing, GivesALoad] => ([0, 0, 71, 70], 2),
        [GivesALoad, GateOpens, IsSet(OWN), GivesALoad] => ([0, 0, 71, 9], 1),
        [GivesALoad, GateOpens, GivesNothing, IsSet(OWN), GivesALoad] => ([0, 0, 71, 70], 2),
        [GivesALoad, GateOpens, GivesNothing, IsGivenALoad(OWN), GivesALoad] => ([0, 0, 71, 70], 2),
        [GivesZero, IsSet(OWN), GivesZero] => ([0, 0, 0, 9], 0),
        [GivesZero, GivesNothing, IsSet(OWN), GivesZero] => ([0; 4], 0),
        [GivesNothing, IsSet(OWN), GivesZero] => ([0; 4], 0),
    );
    // Nor is what the code of a load gives by loads of its own: to another output, and to the node itself.
    given_run_by_run!(
        |gives, gate, starts| {
            if gives == GivesALoad {
                emit {
                    c: async move {
                        starts.fetch_add(1, Ordering::SeqCst);
                        let own: Arc<Semaphore> = gate.clone();
                        emit {
                            b: async move {
                                let loaded: u32 = gated(gate, 70).await;
                                emit { d: loaded + 1 };
                                loaded
                            }
                        };
                        emit { node: gated(own, 50) };
                        1
                    }
                };
            }
        },
        { key: 1u8, init: 0u32 },
        [GivesALoad, GivesALoad, GateOpens, GivesALoad] => ([70, 1, 71, 50], 1),
        [GivesALoad, GivesNothing, GateOpens] => ([70, 1, 0, 0], 1),
        [GivesALoad, GivesNothing, GivesALoad] => ([70, 1, 71, 50], 2),
        [GivesALoad, GivesNothing, GateOpens, GivesALoad] => ([70, 1, 71, 50], 2),
        [GivesALoad, GateOpens, GivesNothing, IsSet(B), GivesALoad] => ([70, 1, 71, 50], 2),
    );
}

/// What a keyed node shows by itself where its maker gives it the load `own(read)` again, and the code of the load for `c`,
/// which goes on, emits `$later` to it before that load has started.
macro_rules! own_value_written_before_its_load_starts {
    ($later:expr) => {{
        let source: SourceHandle<u32> = node!(1);
        let opened: Arc<Semaphore> = Arc::new(Semaphore::new(0));
        let made: Made<(SourceHandle<u32>, SourceHandle<u32>)> = Made::default();
        let kept: Made<(SourceHandle<u32>, SourceHandle<u32>)> = made.clone();
        let _maker = node!(|source| {
            let read: u32 = *source.get();
            let gate: Arc<Semaphore> = opened.clone();
            if read == 2 {
                // On one thread, the load for `c` comes next, then the run that starts the block below.
                opened.add_permits(1);
            }
            let store = node!(
                (c: u32 { init: 0 }) {
                    emit { node: there(read) };
                    emit {
                        c: async move {
                            let loaded: u32 = gated(gate, 7).await;
                            emit { node: $later };
                            loaded
                        }
                    };
                },
                { key: 1u8, init: 0u32 }
            );
            keep(kept, (store.c.clone(), store.node.handle().clone()));
        });
        let (c, own): (SourceHandle<u32>, SourceHandle<u32>) = made_after(&made, 1).await;
        lithia_test::until(|| *own.get() == 1).await;
        source.set(2);
        made_after(&made, 2).await;
        lithia_test::until(|| *c.get() == 7).await;
        lithia::testing::settled(&own).await;
        (*own.get(), *own.state().get())
    }};
}

/// A value that the code of a load gives the node itself stands over the load that its block was yet to start for it.
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn a_value_of_a_loads_code_stands_over_the_own_load_a_block_has_yet_to_start() {
    assert_eq!(own_value_written_before_its_load_starts!(50u32), (50, State::Ready));
}

/// So does a load that it gives.
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn a_load_of_a_loads_code_stands_over_the_own_load_a_block_has_yet_to_start() {
    assert_eq!(own_value_written_before_its_load_starts!(there(50)), (50, State::Ready));
}

/// So does one that failed before the block starts: the node shows that failure, rather than the value from before it.
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 3))]
async fn a_failed_load_of_a_loads_code_stands_over_the_own_load_a_block_has_yet_to_start() {
    events();
    let source: SourceHandle<u32> = node!(1);
    let opened: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    let made: Made<SourceHandle<u32>> = Made::default();
    let kept: Made<SourceHandle<u32>> = made.clone();
    let _maker = node!(|source| {
        let read: u32 = *source.get();
        let gate: Arc<Semaphore> = opened.clone();
        let store = node!(
            (c: u32 { init: 0 }) {
                emit { node: there(read) };
                emit {
                    c: async move {
                        let loaded: u32 = gated(gate, 7).await;
                        emit { node: async { panic!("the later load") } };
                        loaded
                    }
                };
            },
            { key: 1u8, init: 0u32 }
        );
        let own: SourceHandle<u32> = store.node.handle().clone();
        if read == 2 {
            // The block that the refresh leaves starts once this body has ended: after the failure, which is reported then.
            // Opened by a thread of its own: what this one wakes waits for this one.
            std::thread::scope(|threads: &std::thread::Scope<'_, '_>| {
                threads.spawn(|| opened.add_permits(1));
            });
            let since: Instant = Instant::now();
            while !reported(Level::WARN, &["the later load"]) && since.elapsed() < Duration::from_secs(5) {
                std::thread::yield_now();
            }
        }
        keep(kept, own);
    });
    let own: SourceHandle<u32> = made_after(&made, 1).await;
    lithia_test::until(|| *own.get() == 1).await;
    source.set(2);
    made_after(&made, 2).await;
    lithia::testing::settled(&own).await;
    assert_eq!(*own.state().get(), State::Failed);
}
