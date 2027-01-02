// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node at work whose last potential goes, beside its next emission, a reader that comes back, and the end of its time
//! (spec §10.1).

use super::waiting_input::{Notes, all};
use super::*;
use lithia::StateReader;

/// `slow` runs on `n` until its gate opens and gives ten times that; an effect notes what it sees of it in `seen`.
struct SlowNode {
    n: SourceHandle<usize>,
    slow: DerivedHandle<usize>,
    gate: Gate,
    seen: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

fn slow_node(scope: &ModelScope) -> SlowNode {
    let gate: Gate = Gate::default();
    let seen: std::sync::Arc<std::sync::atomic::AtomicUsize> = std::sync::Arc::default();
    let (opens, sees): (Gate, std::sync::Arc<std::sync::atomic::AtomicUsize>) = (gate.clone(), seen.clone());
    let made: SlowNode = scope.batch(|| {
        let n: SourceHandle<usize> = node!(1);
        let slow: DerivedHandle<usize> = node!(async |n| {
            let value: usize = *n.get();
            opens.passed().await;
            value * 10
        });
        node!(|slow| sees.store(*slow.get(), Ordering::SeqCst));
        SlowNode { n, slow, gate, seen }
    });
    scope.flush();
    made
}

/// The last handles on a node at work go as it emits: whichever comes first, its reader sees the value, and both are culled.
#[test]
fn a_fall_beside_the_last_emission_loses_no_value() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let SlowNode { n, slow, gate, seen }: SlowNode = slow_node(&scope);
        let emits: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            gate.open();
            let _: bool = model::run_one();
        });
        drop((n, slow));
        emits.join().unwrap();
        scope.flush();
        assert_eq!(seen.load(Ordering::SeqCst), 10);
        assert_eq!(scope.live(), 0);
    });
}

/// A reader comes back to a marked node as that emits: the value is seen, and the node is there while the reader is only if
/// it came in time; it goes with it.
#[test]
fn a_reader_that_comes_back_beside_the_last_emission_keeps_a_whole_node_or_none() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let SlowNode { n, slow, gate, seen }: SlowNode = slow_node(&scope);
        // Holds nothing until it is cloned.
        let state: StateReader = slow.node.state();
        drop((n, slow));
        let emits: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            gate.open();
            let _: bool = model::run_one();
        });
        let kept: StateReader = state.clone();
        emits.join().unwrap();
        scope.flush();
        assert_eq!(seen.load(Ordering::SeqCst), 10);
        assert_eq!(*kept.get(), State::Ready);
        drop((kept, state));
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// A write reaches a marked node as that emits: the rerun gives its value too, or never starts, so that no run is cut short.
#[test]
fn a_write_beside_the_last_emission_starts_a_run_that_emits_or_none() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let gate: Gate = Gate::default();
        let (starts, seen): (Notes, Notes) = Default::default();
        let (input, price, slow): (SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let input: SourceHandle<u32> = node!(1);
            let price: SourceHandle<u32> = node!(0).scoped();
            let slow: DerivedHandle<u32> = node!(async |input, price| {
                let value: u32 = *input.get() + *price.get();
                starts.lock().unwrap().push(value);
                gate.passed().await;
                value
            });
            node!(|slow| seen.lock().unwrap().push(*slow.get()));
            (input, price, slow)
        });
        scope.flush();
        // Its scoped parent goes, so it is to be culled, though the input is still held.
        drop((price, slow));
        let emits: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            gate.open();
            let _: bool = model::run_one();
        });
        scope.batch(|| input.set(7));
        scope.flush();
        emits.join().unwrap();
        scope.flush();
        assert_eq!(all(&seen).last(), all(&starts).last());
        assert_eq!(scope.live(), 1, "only the input is left");
        drop(input);
    });
}

/// A write reaches a marked node as the load that brings its next emission lands: its reader sees that value, the rerun's, or
/// both, never the older one last, and the node is culled.
#[test]
fn a_write_beside_a_load_that_is_the_last_emission_shows_no_older_value() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let gate: Gate = Gate::default();
        let seen: Notes = Notes::default();
        let (input, price, slow): (SourceHandle<u32>, SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let input: SourceHandle<u32> = node!(1);
            let price: SourceHandle<u32> = node!(0).scoped();
            let slow: DerivedHandle<u32> = node!(|input, price| {
                let (value, opens): (u32, Gate) = (*input.get() + *price.get(), gate.clone());
                emit {
                    node: async move {
                        opens.passed().await;
                        value
                    },
                };
            });
            node!(|slow| seen.lock().unwrap().push(*slow.get()));
            (input, price, slow)
        });
        scope.flush();
        drop((price, slow));
        let lands: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            gate.open();
            let _: bool = model::run_one();
        });
        scope.batch(|| input.set(7));
        scope.flush();
        lands.join().unwrap();
        scope.flush();
        let values: Vec<u32> = all(&seen);
        assert!(values.is_sorted() && values.last() > Some(&0), "saw {values:?}");
        assert_eq!(scope.live(), 1, "only the input is left");
        drop(input);
    });
}

/// A node that a write reaches, and a reader that comes and goes, as the load that brings its last emission lands: its reader
/// saw the value it ends with.
#[test]
fn a_reader_that_comes_and_goes_beside_a_last_load_leaves_no_value_unseen() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let gate: Gate = Gate::default();
        let (seen, ended_on): (Notes, Notes) = Default::default();
        let (input, price, looks, slow) = scope.batch(|| {
            let input: SourceHandle<u32> = node!(1);
            let price: SourceHandle<u32> = node!(0).scoped();
            let looks: SourceHandle<bool> = node!(false);
            let slow: DerivedHandle<u32> = node!(|input, price| {
                let (value, opens): (u32, Gate) = (*input.get() + *price.get(), gate.clone());
                emit {
                    node: async move {
                        opens.passed().await;
                        value
                    },
                };
            });
            node!(|slow| seen.lock().unwrap().push(*slow.get()));
            // Holds the node through what it captured alone.
            node!(|looks| {
                if *looks.get() {
                    ended_on.lock().unwrap().push(*slow.get());
                }
            });
            (input, price, looks, slow)
        });
        scope.flush();
        let state: StateReader = slow.node.state();
        drop((price, slow));
        let lands: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            gate.open();
            let _: bool = model::run_one();
        });
        drop(state.clone());
        scope.batch(|| input.set(7));
        scope.flush();
        lands.join().unwrap();
        scope.flush();
        scope.batch(|| looks.set(true));
        scope.flush();
        assert_eq!(all(&seen).last(), all(&ended_on).last());
        drop((input, looks, state));
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// A write reaches a marked node as the load that brings its last emission lands: the effect its body made on a node that is
/// held lives on, of whichever run.
#[test]
fn what_a_body_made_outlives_a_write_beside_its_last_load() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let gate: Gate = Gate::default();
        let ticks: Notes = Notes::default();
        let (input, price, tick, slow) = scope.batch(|| {
            let input: SourceHandle<u32> = node!(1);
            let price: SourceHandle<u32> = node!(0).scoped();
            let tick: SourceHandle<u32> = node!(0);
            let slow: DerivedHandle<u32> = node!(|input, price| {
                let (value, opens): (u32, Gate) = (*input.get() + *price.get(), gate.clone());
                let sees: Notes = ticks.clone();
                node!(|tick| sees.lock().unwrap().push(*tick.get()));
                emit {
                    node: async move {
                        opens.passed().await;
                        value
                    },
                };
            });
            (input, price, tick, slow)
        });
        scope.flush();
        drop((price, slow));
        let lands: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            gate.open();
            let _: bool = model::run_one();
        });
        scope.batch(|| input.set(7));
        scope.flush();
        lands.join().unwrap();
        scope.flush();
        scope.batch(|| tick.set(5));
        scope.flush();
        assert_eq!(all(&ticks).last(), Some(&5));
        assert_eq!(scope.live(), 3, "the input, the tick and the effect on it");
        drop((input, tick));
    });
}

/// Two readers come back to a node as its last handle drops, the second before it emits: it runs on, whichever thread
/// settles its support.
#[test]
fn a_second_reader_that_comes_before_the_last_emission_holds_a_node_that_runs() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let gate: Gate = Gate::default();
        let sums: Notes = Notes::default();
        let (passes, notes): (Gate, Notes) = (gate.clone(), sums.clone());
        let (price, follows, slow) = scope.batch(|| {
            let (price, follows): (SourceHandle<u32>, SourceHandle<u32>) = (node!(0).scoped(), node!(1));
            let slow: DerivedHandle<u32> = node!(async |price, follows| {
                let sum: u32 = *price.get() + *follows.get();
                notes.lock().unwrap().push(sum);
                passes.passed().await;
                sum
            });
            (price, follows, slow)
        });
        scope.flush();
        // Neither holds anything until it is cloned.
        let (first, second): (StateReader, StateReader) = (slow.node.state(), slow.node.state());
        drop(price);
        scope.flush();
        let comes_first: loom::thread::JoinHandle<(StateReader, StateReader)> =
            loom::thread::spawn(move || (first.clone(), first));
        let comes_second: loom::thread::JoinHandle<(StateReader, StateReader)> = loom::thread::spawn(move || {
            let kept: StateReader = second.clone();
            gate.open();
            (kept, second)
        });
        drop(slow);
        let _: bool = model::run_one();
        let kept: [(StateReader, StateReader); 2] = [comes_first.join().unwrap(), comes_second.join().unwrap()];
        scope.flush();
        scope.batch(|| follows.set(6));
        scope.flush();
        assert_eq!(all(&sums), [1, 6]);
        drop((kept, follows));
    });
}

/// A handle comes as the last one goes on a node at work: it goes on past its next emission.
#[test]
fn a_handle_that_comes_as_the_last_goes_lets_a_node_at_work_emit_again() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (first, second): (Gate, Gate) = Default::default();
        let (first_passes, second_passes): (Gate, Gate) = (first.clone(), second.clone());
        let emitted: Notes = Notes::default();
        let notes: Notes = emitted.clone();
        let (config, price): (SourceHandle<u32>, DerivedHandle<u32>) = scope.batch(|| {
            let config: SourceHandle<u32> = node!(1);
            let price: DerivedHandle<u32> = node!(async |config| {
                let from: u32 = *config.get();
                first_passes.passed().await;
                emit { node: from };
                second_passes.passed().await;
                notes.lock().unwrap().push(from + 1);
                from + 1
            });
            (config, price)
        });
        drop(config);
        scope.flush();
        // Holds nothing until it is cloned.
        let state: StateReader = price.node.state();
        let goes: loom::thread::JoinHandle<()> = loom::thread::spawn(move || drop(price));
        let kept: StateReader = state.clone();
        goes.join().unwrap();
        first.open();
        scope.flush();
        second.open();
        scope.flush();
        assert_eq!(all(&emitted), [2]);
        drop((kept, state));
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// The time for a last emission is over as the node emits: its reader sees the value or its default, and both are culled.
#[test]
fn the_end_of_its_time_beside_the_last_emission_ends_the_node_once() {
    check(|| {
        lithia::testing::no_time_for_last_emissions();
        let scope: ModelScope = ModelScope::new();
        let SlowNode { n, slow, gate, seen }: SlowNode = slow_node(&scope);
        let emits: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            gate.open();
            let _: bool = model::run_one();
        });
        drop((n, slow));
        emits.join().unwrap();
        scope.flush();
        assert!([0, 10].contains(&seen.load(Ordering::SeqCst)));
        assert_eq!(scope.live(), 0);
    });
}

/// A reader comes back to a node as the time for its last emission is over: it ended, or goes on and emits as any other.
#[test]
fn a_reader_that_comes_back_as_the_time_ends_finds_a_node_that_runs_or_none() {
    check(|| {
        lithia::testing::no_time_for_last_emissions();
        let scope: ModelScope = ModelScope::new();
        let SlowNode { n, slow, gate, seen }: SlowNode = slow_node(&scope);
        // Holds nothing until it is cloned.
        let state: StateReader = slow.node.state();
        drop((n, slow));
        let ends: loom::thread::JoinHandle<()> = loom::thread::spawn(|| {
            let _: bool = model::run_one();
        });
        let kept: StateReader = state.clone();
        ends.join().unwrap();
        gate.open();
        scope.flush();
        let goes_on: bool = scope.live() == 3;
        assert_eq!(seen.load(Ordering::SeqCst), if goes_on { 10 } else { 0 });
        assert_eq!(*kept.get(), State::Ready);
        drop((kept, state));
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// The time of a node is over, for a load that hangs, as a run of it emits to an output: a held reader of that
/// sees what it shows.
#[test]
fn the_end_of_its_time_beside_an_emission_to_an_output_leaves_a_held_reader_on_that() {
    check(|| {
        lithia::testing::no_time_for_last_emissions();
        let scope: ModelScope = ModelScope::new();
        let shows: std::sync::Arc<std::sync::atomic::AtomicUsize> = std::sync::Arc::default();
        let seen: std::sync::Arc<std::sync::atomic::AtomicUsize> = std::sync::Arc::default();
        let looks: std::sync::Arc<std::sync::atomic::AtomicUsize> = shows.clone();
        let sees_last: std::sync::Arc<std::sync::atomic::AtomicUsize> = seen.clone();
        let (n, price, look, sees): (SourceHandle<usize>, SourceHandle<usize>, SourceHandle<usize>, DerivedHandle<()>) =
            scope.batch(|| {
                let (n, price, look): (SourceHandle<usize>, SourceHandle<usize>, SourceHandle<usize>) =
                    (node!(1), node!(1).scoped(), node!(1));
                let host = node!(|n, price| (y: usize, hangs: usize) {
                    if *n.get() == *price.get() {
                        emit { hangs: std::future::pending::<usize>() };
                    }
                    emit { y: *n.get() };
                });
                let y: DerivedHandle<usize> = host.y.clone();
                let sees: DerivedHandle<()> = node!(|y| sees_last.store(*y.get(), Ordering::SeqCst));
                // Holds nothing of `y`, which it only looks at.
                let asked: SourceHandle<usize> = look.clone();
                node!(move |asked| {
                    let _: lithia::Ref<usize> = asked.get();
                    looks.store(*y.get(), Ordering::SeqCst);
                });
                (n, price, look, sees)
            });
        scope.flush();
        // Holds nothing until it is cloned, so that the source goes.
        let state: StateReader = sees.node.state();
        drop((price, sees));
        let kept: StateReader = state.clone();
        let ends: loom::thread::JoinHandle<()> = loom::thread::spawn(|| {
            let _: bool = model::run_one();
        });
        scope.batch(|| n.set(2));
        let _: bool = model::run_one();
        ends.join().unwrap();
        scope.flush();
        scope.batch(|| look.set(2));
        scope.flush();
        assert_eq!(seen.load(Ordering::SeqCst), shows.load(Ordering::SeqCst));
        drop((n, look, kept, state));
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// A source and an effect that notes what it sees of it in `seen`.
struct ReadSource {
    price: SourceHandle<usize>,
    seen: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

fn read_source(scope: &ModelScope) -> ReadSource {
    let seen: std::sync::Arc<std::sync::atomic::AtomicUsize> = std::sync::Arc::default();
    let sees: std::sync::Arc<std::sync::atomic::AtomicUsize> = seen.clone();
    let price: SourceHandle<usize> = scope.batch(|| {
        let price: SourceHandle<usize> = node!(1);
        node!(|price| sees.store(*price.get(), Ordering::SeqCst));
        price
    });
    scope.flush();
    ReadSource { price, seen }
}

/// A source's last handle drops as a batch that wrote it is delivered: the effect sees the value, and both are culled.
#[test]
fn a_batch_is_delivered_as_the_last_handle_drops() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let ReadSource { price, seen }: ReadSource = read_source(&scope);
        let (writes, writer): (ModelScope, SourceHandle<usize>) = (scope.clone(), price.clone());
        let written: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            writes.batch(move || {
                writer.set(5);
                drop(writer);
            });
        });
        drop(price);
        written.join().unwrap();
        scope.flush();
        assert_eq!(seen.load(Ordering::SeqCst), 5);
        assert_eq!(scope.live(), 0);
    });
}

/// A source's last handle drops as its load lands: the effect sees the value, and both are culled.
#[test]
fn a_load_lands_as_the_last_handle_drops() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let ReadSource { price, seen }: ReadSource = read_source(&scope);
        let gate: Gate = Gate::default();
        let opens: Gate = gate.clone();
        scope.batch(|| {
            price.load(async move {
                opens.passed().await;
                5
            });
        });
        scope.flush();
        let lands: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            gate.open();
            let _: bool = model::run_one();
        });
        drop(price);
        lands.join().unwrap();
        scope.flush();
        assert_eq!(seen.load(Ordering::SeqCst), 5);
        assert_eq!(scope.live(), 0);
    });
}

/// A maker is disposed of as the first run of an effect it made is due, on a source that nothing else holds: the effect has
/// work to do, so it runs once, and is culled.
#[test]
fn a_first_run_starts_as_the_maker_of_its_node_goes() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let seen: std::sync::Arc<std::sync::atomic::AtomicUsize> = std::sync::Arc::default();
        let sees: std::sync::Arc<std::sync::atomic::AtomicUsize> = seen.clone();
        let maker: DerivedHandle<()> = scope.batch(|| {
            let page: SourceHandle<usize> = node!(5);
            node!(move |page| {
                let sees: std::sync::Arc<std::sync::atomic::AtomicUsize> = sees.clone();
                let x: SourceHandle<usize> = node!(*page.get());
                node!(move |x| sees.store(*x.get(), Ordering::SeqCst));
            })
        });
        assert!(model::run_one(), "the maker's body");
        let runs: loom::thread::JoinHandle<()> = loom::thread::spawn(|| {
            let _: bool = model::run_one();
        });
        lithia::dispose(&maker);
        runs.join().unwrap();
        scope.flush();
        assert_eq!(seen.load(Ordering::SeqCst), 5);
        drop(maker);
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// The last handle on a scoped node at work drops as its run goes on: the node is gone at once, whatever the run has done.
#[test]
fn a_scoped_node_at_work_goes_with_its_last_handle() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let gate: Gate = Gate::default();
        let opens: Gate = gate.clone();
        let (n, slow): (SourceHandle<usize>, DerivedHandle<usize>) = scope.batch(|| {
            let n: SourceHandle<usize> = node!(1);
            let slow: DerivedHandle<usize> = node!(async |n| {
                let value: usize = *n.get();
                opens.passed().await;
                value * 10
            })
            .scoped();
            (n, slow)
        });
        scope.flush();
        let runs: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            gate.open();
            let _: bool = model::run_one();
        });
        drop(slow);
        runs.join().unwrap();
        scope.flush();
        assert_eq!(scope.live(), 1, "the source");
        drop(n);
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// A page runs again as its keyed node, whose scoped parent went, gives its last emission: the node it ends with, taken back or
/// made anew, has run on what the page gave it.
#[test]
fn a_page_that_runs_beside_the_last_emission_of_its_keyed_node_has_one_that_ran_on_its_captures() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let gate: Gate = Gate::default();
        let seen: Notes = Notes::default();
        let (page, price) = scope.batch(|| {
            let (page, price): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(0).scoped());
            node!(|page| {
                let (shown, sees, opens): (u32, Notes, Gate) = (*page.get(), seen.clone(), gate.clone());
                node!(
                    async |price| {
                        sees.lock().unwrap().push(*shown + *price.get());
                        opens.passed().await;
                    },
                    { key: 0u8 }
                );
            });
            (page, price)
        });
        scope.flush();
        drop(price);
        let emits: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            gate.open();
            let _: bool = model::run_one();
        });
        scope.batch(|| page.set(2));
        scope.flush();
        emits.join().unwrap();
        scope.flush();
        assert_eq!(all(&seen), [1, 2]);
        drop(page);
        scope.flush();
        assert_eq!(scope.live(), 0);
    });
}

/// A handle is taken on a node as its last emission is delivered: the node goes on for it, or it holds a constant, which
/// keeps no reader below the scoped node that went.
#[test]
fn a_handle_taken_beside_a_last_emission_holds_a_node_that_runs_or_keeps_no_reader() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let gate: Gate = Gate::default();
        let sums: Notes = Notes::default();
        let (price, follows, held, slow) = scope.batch(|| {
            let (price, follows, held): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
                (node!(0).scoped(), node!(1), node!(2));
            let slow: DerivedHandle<u32> = node!(async |price, follows| {
                let value: u32 = *price.get() + *follows.get();
                gate.passed().await;
                value
            });
            let sees: Notes = sums.clone();
            node!(|slow, held| sees.lock().unwrap().push(*slow.get() + *held.get()));
            (price, follows, held, slow)
        });
        scope.flush();
        let state: StateReader = slow.node.state();
        drop((price, slow));
        let lands: loom::thread::JoinHandle<()> = loom::thread::spawn(move || {
            gate.open();
            let _: bool = model::run_one();
        });
        let kept: StateReader = state.clone();
        scope.flush();
        lands.join().unwrap();
        scope.flush();
        scope.batch(|| follows.set(6));
        scope.flush();
        let runs_on: bool = all(&sums).last() == Some(&8);
        scope.batch(|| held.set(3));
        scope.flush();
        assert_eq!(all(&sums).last(), Some(if runs_on { &9 } else { &3 }));
        drop((kept, state, follows, held));
    });
}
