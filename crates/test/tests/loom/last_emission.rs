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
