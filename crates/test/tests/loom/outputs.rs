// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Outputs: a reader settles on whole runs, writes to different outputs race as sub-nodes do, and a reader reads
//! its host-node's stabilized state (spec §3.7, §7.6).

use super::*;
use loom::sync::atomic::AtomicUsize;

/// Two writers race on the input of a node with two outputs: a reader of both may run on part of an
/// item while it publishes, but its last run sees the last run whole (spec §3.7 rule 2).
#[test]
fn a_reader_of_two_outputs_settles_on_a_whole_run() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, reader): (SourceHandle<i32>, DerivedHandle<(i32, i32)>) = scope.batch(|| {
            let n: SourceHandle<i32> = node!(0);
            let b = node!(|n| (low, also) { emit { low: *n.get(), also: *n.get() } });
            let reader: DerivedHandle<(i32, i32)> = node!(|b.low, b.also| (*b.low.get(), *b.also.get()));
            (n, reader)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = {
            let n: SourceHandle<i32> = n.clone();
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                scope.flush_batch(|| n.update(|v: &i32| v + 1));
            })
        };
        scope.flush_batch(|| n.update(|v: &i32| v + 10));
        other.join().unwrap();
        scope.flush();
        while !model::quiet(&reader) {
            if !model::run_one() {
                loom::thread::yield_now();
            }
        }
        assert!(reader.node.state().get() == State::Ready);
        assert_eq!(*reader.get(), (11, 11));
    });
}

/// Two writers set different outputs of one source node: each output's reader runs once, on its
/// output's latest value, and a write to one never reruns the other's reader (spec §3.7 rules 1, 4).
#[test]
fn racing_writes_to_two_outputs_run_each_reader_once() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let runs: Arc<(AtomicUsize, AtomicUsize)> = Default::default();
        let (s, first, second): (_, DerivedHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
            let s = node!((x: i32, y: i32) { emit { x: 0, y: 0 } });
            let counts: Arc<(AtomicUsize, AtomicUsize)> = runs.clone();
            let first: DerivedHandle<i32> = node!(|s.x| {
                counts.0.fetch_add(1, Ordering::SeqCst);
                *s.x.get()
            });
            let counts: Arc<(AtomicUsize, AtomicUsize)> = runs.clone();
            let second: DerivedHandle<i32> = node!(|s.y| {
                counts.1.fetch_add(1, Ordering::SeqCst);
                *s.y.get()
            });
            (s, first, second)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = {
            let y: SourceHandle<i32> = s.y.clone();
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                scope.flush_batch(|| y.set(2));
            })
        };
        scope.flush_batch(|| s.x.set(1));
        other.join().unwrap();
        scope.flush();
        while !(model::quiet(&first) && model::quiet(&second)) {
            if !model::run_one() {
                loom::thread::yield_now();
            }
        }
        assert_eq!((*first.get(), *second.get()), (1, 2));
        let counted: (usize, usize) = (runs.0.load(Ordering::SeqCst), runs.1.load(Ordering::SeqCst));
        assert_eq!(counted, (2, 2), "a first run each, then one run per write of its output");
    });
}

/// A write to a feed's output races the body's emits, at a first poll that suspends with an emit and at its end: the
/// later commit is kept, the body is not stopped, and the reader settles on the output's value (spec §3.7 rules 2, 4).
#[test]
fn a_write_to_an_output_races_its_feeds_emits() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let ended: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
        let (x, reader): (SourceHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
            let ends: Arc<AtomicBool> = ended.clone();
            let fed = node!((x: i32) async move {
                emit { x: 1 };
                SuspendOnce(false).await;
                emit { x: 2 };
                ends.store(true, Ordering::SeqCst);
            });
            let reader: DerivedHandle<i32> = node!(|fed.x| *fed.x.get());
            (fed.x.clone(), reader)
        });
        let other: loom::thread::JoinHandle<()> = {
            let x: SourceHandle<i32> = x.clone();
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                scope.flush_batch(|| x.set(3));
            })
        };
        scope.settle(&x);
        other.join().unwrap();
        scope.flush();
        scope.settle(&reader);
        let last: i32 = *x.get();
        assert!(last == 2 || last == 3, "the body's last emit or the write, whichever committed later: {last}");
        assert_eq!(*reader.get(), last);
        assert!(x.node.state().get() == State::Ready);
        assert!(ended.load(Ordering::SeqCst), "the write stopped the body");
    });
}

/// Two writers race a failing and a recovering input of a host-node: whichever lands last, the reader of the state of an
/// output that fails with it reads the state the node ends with, stabilized through the state stamp (spec §7.6).
#[test]
fn a_reader_of_an_outputs_state_reads_its_hosts_stabilized_state() {
    // The reader meets the second run between its start and its failure only at the fourth preemption.
    check_with_preemptions(4, || {
        let scope: ModelScope = ModelScope::new();
        let (n, out, stabilized): (SourceHandle<i32>, DerivedHandle<i32>, DerivedHandle<bool>) = scope.batch(|| {
            let n: SourceHandle<i32> = node!(0);
            // An odd input divides by zero: the node fails, and recovers at the next even one.
            let b = node!(|n| (value { resilience: NONE }) { emit { value: 1 / (*n.get() % 2 - 1) } });
            let out: DerivedHandle<i32> = b.value.clone();
            let stabilized: DerivedHandle<bool> = node!(|b.value, b.value.node.state()| {
                let _: i32 = *b.value.get();
                b.value.node.state().get() == State::Failed
            });
            (n, out, stabilized)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = {
            let n: SourceHandle<i32> = n.clone();
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                scope.flush_batch(|| n.set(1));
            })
        };
        scope.flush_batch(|| n.set(2));
        other.join().unwrap();
        scope.flush();
        while !(model::quiet(&out) && model::quiet(&stabilized)) {
            if !model::run_one() {
                loom::thread::yield_now();
            }
        }
        let failed: bool = out.node.state().get() == State::Failed;
        assert_eq!(failed, *n.get() == 1);
        assert_eq!(*stabilized.get(), failed, "the reader was stabilized on a state the node no longer has");
    });
}

/// A run that reads a write of an output as it lands publishes under a newer stamp than the write's,
/// and the equal rerun still releases the end of the chain (spec §7.2 Settling unchanged, §11.4 step 5).
#[test]
fn a_write_to_an_output_read_as_it_lands_reaches_the_end_of_the_chain() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        // Set until the first runs are done, so they do not wait.
        let started: Arc<AtomicBool> = Arc::new(AtomicBool::new(true));
        let (x, d): (SourceHandle<i32>, DerivedHandle<i32>) = scope.batch(|| {
            let s = node!((x: i32) { emit { x: 0 } });
            let started: Arc<AtomicBool> = started.clone();
            let c: DerivedHandle<i32> = node!(|s.x| {
                // The run for `x = 1`, the first since the mark was cleared, waits to read `x = 2`.
                if !started.swap(true, Ordering::SeqCst) {
                    while *s.x.get() != 2 {
                        loom::thread::yield_now();
                    }
                }
                *s.x.get() * 2
            });
            let d: DerivedHandle<i32> = node!(|c| *c.get() + 1);
            (s.x.clone(), d)
        });
        scope.flush();
        // Cleared for the run the first write starts.
        started.store(false, Ordering::SeqCst);
        let other: loom::thread::JoinHandle<()> = {
            let (x, d, started): (SourceHandle<i32>, DerivedHandle<i32>, Arc<AtomicBool>) =
                (x.clone(), d.clone(), started.clone());
            loom::thread::spawn(move || {
                // Written once that run has started.
                ModelScope::new().flush_batch(|| {
                    wait_for(&started);
                    x.set(2);
                });
                assert_eq!(*d.get(), 5, "flush returned before the chain's end saw the run that read x = 2");
            })
        };
        scope.flush_batch(|| x.set(1));
        other.join().unwrap();
        assert_eq!(*d.get(), 5);
    });
}

/// An output is disposed as its body emits to it and to another: the ghost takes no emit from then on, and the
/// reader of both settles on the other's value (spec §3.7, §10.4).
#[test]
fn an_output_is_disposed_as_its_body_emits() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (n, host, reader) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let host = node!(|n| (x: u32 { disposed: lithia::disposed::MASK }, y: u32) {
                emit { x: *n.get() };
                emit { y: *n.get() };
            });
            let reader: DerivedHandle<(u32, u32)> = node!(|host.x, host.y| (*host.x.get(), *host.y.get()));
            (n, host, reader)
        });
        scope.flush();
        scope.batch(|| n.set(2));
        let emits: loom::thread::JoinHandle<()> = worker(1);
        scope.batch(|| lithia::dispose(&host.x));
        // A ghost under `MASK` shows what it held as it was disposed, so an emit that lands later shows.
        let held: u32 = *host.x.get();
        emits.join().unwrap();
        while model::run_one() {}
        scope.flush();
        assert_eq!(*host.x.get(), held, "an emit landed in a ghost");
        assert_eq!((*host.y.get(), *reader.get()), (2, (held, 2)));
        assert!(model::quiet(&reader) && reader.node.state().get() == State::Ready);
    });
}

/// A node that depends on one output, or on two, is created as the first is disposed: with nothing else nothing keeps it;
/// with the other it lives, supported through that edge alone, and goes with its host-node (spec §10.1, §10.4).
#[test]
fn a_creation_races_the_disposal_of_an_output_it_depends_on() {
    for with_another in [false, true] {
        check(move || {
            let scope: ModelScope = ModelScope::new();
            let host = scope.batch(|| node!((x: u32, y: u32) {}));
            let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = (host.x.clone(), host.y.clone());
            let creator: loom::thread::JoinHandle<ModelScope> = loom::thread::spawn(move || {
                let there: ModelScope = ModelScope::new();
                there.batch(|| {
                    let _: DerivedHandle<u32> = if with_another { node!(|x, y| *y.get()) } else { node!(|x| *x.get()) };
                });
                drop((x, y));
                there
            });
            scope.batch(|| lithia::dispose(&host.x));
            let there: ModelScope = creator.join().unwrap();
            scope.flush();
            there.flush();
            while model::run_one() {}
            assert_eq!(there.live(), usize::from(with_another), "held by its edge to the output that is left");
            drop(host);
            scope.flush();
            there.flush();
            assert_eq!((scope.live(), there.live()), (0, 0), "an edge to the disposed output still supports it");
        });
    }
}

/// The last outside handle of a scoped output drops as a body that captured it makes a memo on it: whichever came
/// first, the memo ends with it, so it holds no effect that depends on it (spec §10.2).
#[test]
fn a_scoped_output_is_let_go_of_as_a_body_makes_a_memo_on_it() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = scope.batch(|| {
            let host = node!((x: u32, y: u32) {});
            (host.x.clone(), host.y.clone())
        });
        x.node.scope();
        let slot: Arc<loom::sync::Mutex<Option<DerivedHandle<u32>>>> = Arc::new(loom::sync::Mutex::new(None));
        let made: Arc<loom::sync::Mutex<Option<DerivedHandle<u32>>>> = slot.clone();
        let maker: DerivedHandle<()> = scope.batch(|| {
            let x: SourceHandle<u32> = x.clone();
            node!(|y| {
                let _ = y.get();
                *made.lock().unwrap() = Some(node!(|x| *x.get()));
            })
        });
        let runs: loom::thread::JoinHandle<()> = worker(1);
        drop(x);
        runs.join().unwrap();
        while model::run_one() {}
        let memo: DerivedHandle<u32> = slot.lock().unwrap().take().expect("made by the body's run");
        scope.batch(|| {
            let _: DerivedHandle<u32> = node!(|memo| *memo.get());
        });
        drop(memo);
        while model::run_one() {}
        scope.flush();
        assert_eq!(
            scope.live(),
            2,
            "the memo ended with its scoped parent and left its maker, and no effect outlived it"
        );
        drop(maker);
    });
}

/// A body scopes an output it captured as the last outside handle of that output drops: what depends on it stops,
/// whichever came first (spec §10.2).
#[test]
fn an_output_is_scoped_as_its_last_handle_drops() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = scope.batch(|| {
            let host = node!((x: u32, y: u32) {});
            (host.x.clone(), host.y.clone())
        });
        scope.batch(|| {
            let _: DerivedHandle<u32> = node!(|x| *x.get());
        });
        scope.flush();
        while model::run_one() {}
        let scopes: DerivedHandle<()> = scope.batch(|| {
            let x: SourceHandle<u32> = x.clone();
            node!(|y| {
                let _ = y.get();
                x.node.scope();
            })
        });
        let runs: loom::thread::JoinHandle<()> = worker(1);
        drop(x);
        runs.join().unwrap();
        while model::run_one() {}
        scope.flush();
        assert_eq!(scope.live(), 2, "the reader outlived the handles of the scoped output it depends on");
        // It reads `y` and may write `x`, which share a record, so the two hold each other (docs/known_bugs.md).
        lithia::dispose(&scopes);
    });
}

/// The runtime shuts down as a body emits, which ends the run: the node fails, and with it the output that doesn't
/// withstand that, while the other has what it was given, or waits for its first value (spec §9.2, §11.3).
#[test]
fn a_runtime_shuts_down_as_a_body_emits() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let host = scope.batch(|| {
            node!((kept: u32, strict: u32 { resilience: NONE }) async {
                SuspendOnce(false).await;
                emit { kept: 5, strict: 6 };
                std::future::pending::<()>().await
            })
        });
        assert!(model::run_one(), "the body's first poll");
        let emits: loom::thread::JoinHandle<()> = worker(1);
        model::shut_down();
        emits.join().unwrap();
        scope.flush();
        let kept: (State, u32) = (*host.kept.node.state().get(), *host.kept.get());
        assert!([(State::Ready, 5), (State::Pending, 0)].contains(&kept), "{kept:?}");
        let failure: Option<std::sync::Arc<lithia::Failure>> = (*host.strict.node.error().get()).clone();
        assert_eq!(failure.expect("a failure").message, "runtime shut down");
        assert_eq!([*host.strict.node.state().get(), *host.node.state().get()], [State::Failed; 2]);
    });
}

/// A body past its first poll emits an output as a parent fails its node: the value lands, the output fails with its
/// host-node, and its reader, which fails with it, is told (spec §3.6, §9.2).
#[test]
fn an_output_emitted_as_a_parent_fails_its_node_tells_its_readers_it_failed() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let gate: Gate = Gate::default();
        let (n, host, reader) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let parent: DerivedHandle<u32> = node!(|n| 100 / *n.get());
            let host = node!(async |parent| (y: u32 { resilience: NONE }) {
                let value: u32 = *parent.get();
                gate.passed().await;
                emit { y: value };
            }, { resilience: NONE });
            let reader: DerivedHandle<u32> = node!(|host.y| *host.y.get(), { resilience: NONE });
            (n, host, reader)
        });
        scope.flush();
        gate.open();
        let fails: loom::thread::JoinHandle<()> = {
            let scope: ModelScope = scope.clone();
            loom::thread::spawn(move || scope.flush_batch(|| n.set(0)))
        };
        // The poll that emits.
        model::run_one();
        fails.join().unwrap();
        scope.settle(&reader);
        let states: [State; 3] = [*host.node.state().get(), *host.y.node.state().get(), *reader.node.state().get()];
        assert_eq!(states, [State::Failed; 3], "the host-node, its output and that output's reader");
        assert_eq!(*host.y.get(), 100, "the run goes on");
    });
}

/// A parent fails a node as its first poll suspends: whether the failure comes before the poll's release or after it, a
/// strict child and a reader of the node's state are told (spec §7.2, §7.6, §9.2).
#[test]
fn a_node_failed_by_a_parent_as_its_first_poll_suspends_tells_its_children() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (input, n, host, child, told) = scope.batch(|| {
            let input: SourceHandle<u32> = node!(1);
            let n: SourceHandle<u32> = node!(1);
            let parent: DerivedHandle<u32> = node!(|n| 100 / *n.get());
            let host: DerivedHandle<u32> = node!(async |input, parent| {
                let value: u32 = *input.get() + *parent.get();
                if *input.get() == 2 {
                    std::future::pending::<()>().await;
                }
                value
            }, { resilience: NONE });
            let child: DerivedHandle<u32> = node!(|host| *host.get(), { resilience: NONE });
            let told: DerivedHandle<bool> = node!(|host.node.state() as state| *state.get() == State::Failed);
            (input, n, host, child, told)
        });
        scope.flush();
        scope.batch(|| input.set(2));
        let fails: loom::thread::JoinHandle<()> = {
            let scope: ModelScope = scope.clone();
            loom::thread::spawn(move || {
                scope.batch(|| n.set(0));
                model::run_one();
            })
        };
        // The poll that suspends, or the parent's run.
        model::run_one();
        fails.join().unwrap();
        scope.flush();
        assert_eq!([*host.node.state().get(), *child.node.state().get()], [State::Failed; 2], "the node and its child");
        assert!(*told.get(), "the reader of its state");
        // Its body waits for good.
        lithia::dispose(&host);
    });
}

/// As above, with two outputs in one `emit`, each a write of its own: neither ends the failure, so a reader of the second
/// is told too (spec §3.6, §9.2).
#[test]
fn two_outputs_emitted_as_a_parent_fails_their_node_both_fail() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let gate: Gate = Gate::default();
        let (n, host, reader) = scope.batch(|| {
            let n: SourceHandle<u32> = node!(1);
            let parent: DerivedHandle<u32> = node!(|n| 100 / *n.get());
            let host = node!(async |parent| (a: u32 { resilience: NONE }, b: u32 { resilience: NONE }) {
                let value: u32 = *parent.get();
                gate.passed().await;
                emit { a: value, b: value };
            }, { resilience: NONE });
            let reader: DerivedHandle<u32> = node!(|host.b| *host.b.get(), { resilience: NONE });
            (n, host, reader)
        });
        scope.flush();
        gate.open();
        let fails: loom::thread::JoinHandle<()> = {
            let scope: ModelScope = scope.clone();
            loom::thread::spawn(move || scope.flush_batch(|| n.set(0)))
        };
        // The poll that emits.
        model::run_one();
        fails.join().unwrap();
        scope.settle(&reader);
        let states: [State; 3] = [*host.a.node.state().get(), *host.b.node.state().get(), *reader.node.state().get()];
        assert_eq!(states, [State::Failed; 3], "each output, and the reader of the second");
    });
}
