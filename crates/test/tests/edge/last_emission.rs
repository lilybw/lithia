// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node that is to be culled while it is at work: it is culled after its next emission (spec §1, §10.1).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use lithia::{Accessor, DerivedHandle, SourceHandle, State, StateReader, node};
use lithia_test::until;
use tokio::sync::Semaphore;

/// Counts the bodies dropped with it.
struct NotesItsDrop(Arc<AtomicUsize>);

impl Drop for NotesItsDrop {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// A clock on `config` that emits `config * 10 + n` for its `n`th permit, and an effect that notes each value.
struct Clock {
    config: SourceHandle<u32>,
    clock: Option<DerivedHandle<u32>>,
    ticks: Arc<Semaphore>,
    seen: Arc<Mutex<Vec<u32>>>,
    /// How many of its runs have ended or were dropped.
    ended: Arc<AtomicUsize>,
}

impl Clock {
    fn new() -> Clock {
        let config: SourceHandle<u32> = node!(1);
        let ticks: Arc<Semaphore> = Arc::new(Semaphore::new(0));
        let ended: Arc<AtomicUsize> = Arc::default();
        let (permits, drops): (Arc<Semaphore>, Arc<AtomicUsize>) = (ticks.clone(), ended.clone());
        let clock: DerivedHandle<u32> = node!(async |config| {
            let _ends: NotesItsDrop = NotesItsDrop(drops.clone());
            let base: u32 = *config.get() * 10;
            emit { node: base };
            let mut n: u32 = 0;
            loop {
                permits.acquire().await.unwrap().forget();
                n += 1;
                emit { node: base + n };
                // Two values of one poll are one emission, the later one.
                tokio::task::yield_now().await;
            }
        });
        let seen: Arc<Mutex<Vec<u32>>> = Arc::default();
        let sees: Arc<Mutex<Vec<u32>>> = seen.clone();
        node!(|clock| sees.lock().unwrap().push(*clock.get()));
        Clock { config, clock: Some(clock), ticks, seen, ended }
    }

    fn seen(&self) -> Vec<u32> {
        self.seen.lock().unwrap().clone()
    }

    /// Lets the clock tick once, and waits until its effect has seen `seen`.
    async fn ticks_once(&self, seen: &[u32]) {
        self.ticks.add_permits(1);
        until(|| *self.seen.lock().unwrap() == seen).await;
    }
}

/// An effect that is running as its source's last handle drops ends its run, and is culled with it.
#[lithia::test]
async fn a_run_under_way_goes_on_as_the_last_handle_drops() {
    let base: usize = lithia::testing::live_nodes().await;
    let gate: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    let seen: Arc<Mutex<Vec<u32>>> = Arc::default();
    let n: SourceHandle<u32> = node!(1);
    let (opens, sees): (Arc<Semaphore>, Arc<Mutex<Vec<u32>>>) = (gate.clone(), seen.clone());
    node!(async |n| {
        let value: u32 = *n.get();
        opens.acquire().await.unwrap().forget();
        sees.lock().unwrap().push(value);
    });
    lithia::flush().await;
    drop(n);
    lithia::flush().await;
    assert!(seen.lock().unwrap().is_empty());
    gate.add_permits(1);
    until(|| !seen.lock().unwrap().is_empty()).await;
    assert_eq!(*seen.lock().unwrap(), [1]);
    until_live(base).await;
}

/// A clock nothing can change any more ticks once more, which its children see; its body goes no further.
#[lithia::test]
async fn a_node_that_can_change_no_more_ends_with_its_next_emission() {
    let base: usize = lithia::testing::live_nodes().await;
    let mut clock: Clock = Clock::new();
    lithia::flush().await;
    clock.ticks_once(&[10, 11]).await;
    let Clock { config, ticks, seen, ended, .. } = {
        clock.clock = None;
        clock
    };
    drop(config);
    lithia::flush().await;
    assert_eq!(ended.load(Ordering::SeqCst), 0, "it is at work");
    ticks.add_permits(2);
    until(|| ended.load(Ordering::SeqCst) == 1).await;
    until_live(base).await;
    assert_eq!(*seen.lock().unwrap(), [10, 11, 12]);
    assert_eq!(ticks.available_permits(), 1, "the body goes no further");
}

/// A reader that comes back before that emission lets the node go on; as it drops, the node ends with its next one
/// after all.
#[lithia::test]
async fn a_reader_that_comes_back_lets_a_node_go_on() {
    let clock: Clock = Clock::new();
    lithia::flush().await;
    // Reaches nothing until it is cloned.
    let state: StateReader = clock.clock.as_ref().unwrap().node.state();
    let Clock { config, clock: handle, ticks, seen, ended } = clock;
    drop((config, handle));
    lithia::flush().await;
    let kept: StateReader = state.clone();
    for expected in [&[10, 11][..], &[10, 11, 12]] {
        ticks.add_permits(1);
        until(|| *seen.lock().unwrap() == expected).await;
    }
    assert_eq!(ended.load(Ordering::SeqCst), 0, "a reader holds it");
    drop((kept, state));
    ticks.add_permits(2);
    until(|| ended.load(Ordering::SeqCst) == 1).await;
    assert_eq!(*seen.lock().unwrap(), [10, 11, 12, 13]);
}

/// Once it has ended, a node a reader still holds keeps its last value, which its stream gives before it ends.
#[lithia::test]
async fn an_ended_node_that_a_reader_holds_keeps_its_last_value() {
    let mut clock: Clock = Clock::new();
    let mut values: lithia::Changes<u32> = clock.clock.as_ref().unwrap().changes();
    lithia::flush().await;
    assert_eq!(*values.next().await.unwrap(), 10);
    // Holds the node, and reaches nothing until it is cloned.
    let state: StateReader = clock.clock.take().unwrap().node.state();
    let Clock { config, ticks, ended, .. } = clock;
    drop(config);
    ticks.add_permits(1);
    assert_eq!(*values.next().await.unwrap(), 11);
    assert!(values.next().await.is_none(), "the stream ends with the node");
    until(|| ended.load(Ordering::SeqCst) == 1).await;
    assert_eq!(*state.get(), State::Ready);
}

/// The value of a run that a newer change has overtaken is no last emission: the run on that change gives it, though the
/// change came once the node was to be culled.
#[lithia::test]
async fn a_node_with_a_run_due_ends_with_that_run() {
    let base: usize = lithia::testing::live_nodes().await;
    let gate: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    let seen: Arc<Mutex<Vec<u32>>> = Arc::default();
    let (n, price): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(2).scoped());
    let (opens, sees): (Arc<Semaphore>, Arc<Mutex<Vec<u32>>>) = (gate.clone(), seen.clone());
    let doubled: DerivedHandle<u32> = node!(async |n, price| {
        let value: u32 = *n.get() * *price.get();
        opens.acquire().await.unwrap().forget();
        value
    });
    node!(|doubled| sees.lock().unwrap().push(*doubled.get()));
    lithia::flush().await;
    drop((price, doubled));
    n.set(2);
    lithia::flush().await;
    gate.add_permits(2);
    until(|| seen.lock().unwrap().last() == Some(&4)).await;
    until_live(base + 1).await;
    assert_eq!(seen.lock().unwrap().last(), Some(&4));
}

/// A run that ends without a value, by a panic, ends the node too.
#[lithia::test]
async fn a_run_that_fails_ends_a_node_that_can_change_no_more() {
    let base: usize = lithia::testing::live_nodes().await;
    let gate: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    let opens: Arc<Semaphore> = gate.clone();
    let failed: Arc<AtomicUsize> = Arc::default();
    let fails: Arc<AtomicUsize> = failed.clone();
    let n: SourceHandle<u32> = node!(1);
    let doubled: DerivedHandle<u32> = node!(async |n| {
        let value: u32 = *n.get();
        opens.acquire().await.unwrap().forget();
        assert_eq!(value, 2, "it always fails");
        value
    });
    let state: StateReader = doubled.node.state();
    node!(|state| {
        if *state.get() == State::Failed {
            fails.fetch_add(1, Ordering::SeqCst);
        }
    });
    lithia::flush().await;
    drop((n, doubled, state));
    gate.add_permits(1);
    until(|| failed.load(Ordering::SeqCst) == 1).await;
    until_live(base).await;
}

/// A node that nothing reaches while its own load is awaited is culled as that lands, with its value seen.
#[lithia::test]
async fn a_node_ends_as_the_load_it_awaits_lands() {
    let base: usize = lithia::testing::live_nodes().await;
    let gate: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    let opens: Arc<Semaphore> = gate.clone();
    let seen: Arc<Mutex<Vec<u32>>> = Arc::default();
    let sees: Arc<Mutex<Vec<u32>>> = seen.clone();
    let n: SourceHandle<u32> = node!(3);
    let loaded: DerivedHandle<u32> = node!(|n| {
        let (value, opens): (u32, Arc<Semaphore>) = (*n.get(), opens.clone());
        emit {
            node: async move {
                opens.acquire().await.unwrap().forget();
                value
            },
        };
    });
    node!(|loaded| sees.lock().unwrap().push(*loaded.get()));
    lithia::flush().await;
    drop((n, loaded));
    lithia::flush().await;
    assert_eq!(*seen.lock().unwrap(), [0], "its default until then");
    gate.add_permits(1);
    until(|| *seen.lock().unwrap() == [0, 3]).await;
    until_live(base).await;
}

/// Who hands over the load of [`emits_in_its_first_step`].
#[derive(Clone, Copy, Debug)]
enum HandedOverBy {
    Body,
    LoadOfAnOutput,
}

/// A node whose load, handed over as `given` opens, emits `city * 10` in its first step and gives `city * 10 + 1` as `fetched`
/// opens; `ended` counts the loads that are gone.
fn emits_in_its_first_step(
    by: HandedOverBy,
    city: &SourceHandle<u32>,
    given: &Arc<Semaphore>,
    fetched: &Arc<Semaphore>,
    ended: &Arc<AtomicUsize>,
) -> Accessor<u32> {
    let (given, fetched, ended): (Arc<Semaphore>, Arc<Semaphore>, Arc<AtomicUsize>) =
        (given.clone(), fetched.clone(), ended.clone());
    match by {
        HandedOverBy::Body => {
            let price: DerivedHandle<u32> = node!(async |city| {
                let (value, fetched): (u32, Arc<Semaphore>) = (*city.get() * 10, fetched.clone());
                let ends: NotesItsDrop = NotesItsDrop(ended.clone());
                given.acquire().await.unwrap().forget();
                emit {
                    node: async move {
                        let _ends: NotesItsDrop = ends;
                        emit { node: value };
                        fetched.acquire().await.unwrap().forget();
                        value + 1
                    },
                };
            });
            price.accessor()
        }
        HandedOverBy::LoadOfAnOutput => {
            let price = node!(|city| (rate: u32) {
                let (value, given): (u32, Arc<Semaphore>) = (*city.get() * 10, given.clone());
                let (fetched, ends): (Arc<Semaphore>, NotesItsDrop) = (fetched.clone(), NotesItsDrop(ended.clone()));
                emit {
                    rate: async move {
                        given.acquire().await.unwrap().forget();
                        emit {
                            node: async move {
                                let _ends: NotesItsDrop = ends;
                                emit { node: value };
                                fetched.acquire().await.unwrap().forget();
                                value + 1
                            },
                        };
                        5
                    },
                };
            });
            price.node.handle().accessor()
        }
    }
}

/// What a load emits in its first step is an emission as any other: a node let go of ends with it, and the load goes.
#[lithia::test]
async fn a_node_ends_with_what_its_load_emits_in_its_first_step() {
    ends_with_the_first_item(HandedOverBy::Body).await;
}

/// So it does where the code of another load hands that one over, in a later step.
#[lithia::test]
async fn a_node_ends_with_what_a_load_handed_over_by_another_emits_in_its_first_step() {
    ends_with_the_first_item(HandedOverBy::LoadOfAnOutput).await;
}

/// Lets go of the node of [`emits_in_its_first_step`] before its load is given, and sees it end with the load's first item.
async fn ends_with_the_first_item(by: HandedOverBy) {
    let base: usize = lithia::testing::live_nodes().await;
    let (given, fetched): (Arc<Semaphore>, Arc<Semaphore>) = (Arc::new(Semaphore::new(0)), Arc::new(Semaphore::new(0)));
    let ended: Arc<AtomicUsize> = Arc::default();
    let seen: Arc<Mutex<Vec<u32>>> = Arc::default();
    let sees: Arc<Mutex<Vec<u32>>> = seen.clone();
    let city: SourceHandle<u32> = node!(1);
    let price: Accessor<u32> = emits_in_its_first_step(by, &city, &given, &fetched, &ended);
    node!(|price| sees.lock().unwrap().push(*price.get()));
    lithia::flush().await;
    drop((city, price));
    lithia::flush().await;
    given.add_permits(1);
    until(|| seen.lock().unwrap().contains(&10)).await;
    // Lets the load go on, if the node has not ended.
    lithia::flush().await;
    fetched.add_permits(1);
    until(|| ended.load(Ordering::SeqCst) == 1).await;
    until_live(base).await;
    assert_eq!(*seen.lock().unwrap(), [0, 10]);
}

/// A node let go of once it has given what its load emitted in its first step has yet to emit: it ends with the load's value.
#[lithia::test]
async fn a_node_let_go_of_after_its_loads_first_step_awaits_the_load() {
    for by in [HandedOverBy::Body, HandedOverBy::LoadOfAnOutput] {
        let base: usize = lithia::testing::live_nodes().await;
        let (given, fetched): (Arc<Semaphore>, Arc<Semaphore>) =
            (Arc::new(Semaphore::new(1)), Arc::new(Semaphore::new(0)));
        let ended: Arc<AtomicUsize> = Arc::default();
        let seen: Arc<Mutex<Vec<u32>>> = Arc::default();
        let sees: Arc<Mutex<Vec<u32>>> = seen.clone();
        let city: SourceHandle<u32> = node!(1);
        let price: Accessor<u32> = emits_in_its_first_step(by, &city, &given, &fetched, &ended);
        node!(|price| sees.lock().unwrap().push(*price.get()));
        until(|| seen.lock().unwrap().contains(&10)).await;
        drop((city, price));
        lithia::flush().await;
        assert_eq!(ended.load(Ordering::SeqCst), 0, "{by:?}");
        fetched.add_permits(1);
        until_live(base).await;
        assert_eq!(seen.lock().unwrap().last(), Some(&11), "{by:?}");
    }
}

/// What its body emits beside a load it hands over is not the last: the node ends with the load's value.
#[lithia::test]
async fn a_node_awaits_the_load_its_body_hands_over_after_an_emit() {
    let base: usize = lithia::testing::live_nodes().await;
    let (given, fetched): (Arc<Semaphore>, Arc<Semaphore>) = (Arc::new(Semaphore::new(0)), Arc::new(Semaphore::new(0)));
    let seen: Arc<Mutex<Vec<u32>>> = Arc::default();
    let (gives, fetches, sees): (Arc<Semaphore>, Arc<Semaphore>, Arc<Mutex<Vec<u32>>>) =
        (given.clone(), fetched.clone(), seen.clone());
    let city: SourceHandle<u32> = node!(1);
    let price: DerivedHandle<u32> = node!(async |city| {
        let (value, fetched): (u32, Arc<Semaphore>) = (*city.get() * 10, fetches.clone());
        gives.acquire().await.unwrap().forget();
        emit { node: value };
        emit {
            node: async move {
                fetched.acquire().await.unwrap().forget();
                value + 1
            },
        };
    });
    node!(|price| sees.lock().unwrap().push(*price.get()));
    lithia::flush().await;
    drop((city, price));
    lithia::flush().await;
    given.add_permits(1);
    until(|| *seen.lock().unwrap() == [0, 10]).await;
    fetched.add_permits(1);
    until_live(base).await;
    assert_eq!(*seen.lock().unwrap(), [0, 10, 11]);
}

/// A run owed to a node nothing reached goes on as what asked for it goes again: the node ends with it.
#[lithia::test]
async fn a_node_ends_with_the_run_it_owed() {
    let base: usize = lithia::testing::live_nodes().await;
    let gate: Arc<Semaphore> = Arc::new(Semaphore::new(1));
    let started: Arc<Mutex<Vec<u32>>> = Arc::default();
    let price: SourceHandle<u32> = node!(1).scoped();
    let rate: SourceHandle<u32> = node!(1);
    let (opens, starts): (Arc<Semaphore>, Arc<Mutex<Vec<u32>>>) = (gate.clone(), started.clone());
    let total: DerivedHandle<u32> = node!(async |price, rate| {
        let total: u32 = *price.get() * *rate.get();
        starts.lock().unwrap().push(total);
        opens.acquire().await.unwrap().forget();
        total
    });
    // Holds the node, and reaches nothing until it is cloned.
    let state: StateReader = total.node.state();
    until(|| *state.get() == State::Ready).await;
    drop((price, total));
    rate.set(2);
    lithia::flush().await;
    assert_eq!(*started.lock().unwrap(), [1], "nothing reaches it");
    let back: StateReader = state.clone();
    until(|| *started.lock().unwrap() == [1, 2]).await;
    drop((back, state));
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 3, "it is at work, and holds what it read");
    gate.add_permits(1);
    until_live(base + 1).await;
    rate.set(3);
    lithia::flush().await;
    assert_eq!(*started.lock().unwrap(), [1, 2]);
}

/// Waits until `base` nodes are left.
async fn until_live(base: usize) {
    while lithia::testing::live_nodes().await != base {
        tokio::task::yield_now().await;
    }
}

/// A chain at work ends from the top: each node with the emission the one above it caused.
#[lithia::test]
async fn each_node_of_a_chain_ends_with_the_last_value_of_the_one_above() {
    let base: usize = lithia::testing::live_nodes().await;
    let mut clock: Clock = Clock::new();
    let middle: DerivedHandle<u32> = {
        let clock: Accessor<u32> = clock.clock.as_ref().unwrap().accessor();
        node!(async |clock| {
            let value: u32 = *clock.get();
            tokio::task::yield_now().await;
            value + 100
        })
    };
    let seen: Arc<Mutex<Vec<u32>>> = Arc::default();
    let sees: Arc<Mutex<Vec<u32>>> = seen.clone();
    node!(|middle| sees.lock().unwrap().push(*middle.get()));
    drop(middle);
    lithia::flush().await;
    until(|| *seen.lock().unwrap() == [0, 110]).await;
    clock.clock = None;
    assert_eq!(clock.seen(), [10]);
    let Clock { config, ticks, .. } = clock;
    drop(config);
    ticks.add_permits(1);
    until(|| *seen.lock().unwrap() == [0, 110, 111]).await;
    until_live(base).await;
}

/// A node that reads a scoped one is to be culled as the last handle on that goes, though its other parent lives: at work, it
/// ends its run first, and what reads it sees the value.
#[lithia::test]
async fn a_run_below_a_scoped_node_goes_on_as_that_goes() {
    let base: usize = lithia::testing::live_nodes().await;
    let gate: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    let started: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    let seen: Arc<Mutex<Vec<u32>>> = Arc::default();
    let price: SourceHandle<u32> = node!(2).scoped();
    let rate: SourceHandle<u32> = node!(10);
    let (opens, starts): (Arc<Semaphore>, Arc<Semaphore>) = (gate.clone(), started.clone());
    let total: DerivedHandle<u32> = node!(async |price, rate| {
        let total: u32 = *price.get() * *rate.get();
        starts.add_permits(1);
        opens.acquire().await.unwrap().forget();
        total
    });
    let sees: Arc<Mutex<Vec<u32>>> = seen.clone();
    node!(|total, rate| sees.lock().unwrap().push(*total.get() + *rate.get()));
    drop(total);
    started.acquire().await.unwrap().forget();
    drop(price);
    lithia::flush().await;
    gate.add_permits(1);
    until(|| seen.lock().unwrap().last() == Some(&30)).await;
    until_live(base + 1).await;
    rate.set(11);
    lithia::flush().await;
    assert_eq!(seen.lock().unwrap().last(), Some(&30), "both were culled, though `rate` lives");
}
