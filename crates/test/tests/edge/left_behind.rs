// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a body made is a node like any other once its maker is gone, and is replaced as its maker runs again (spec §7.2, §10.1).

use std::sync::{Arc, Mutex};

use lithia::{DerivedHandle, SourceHandle, State, StateReader, dispose, node};
use lithia_test::until;
use tokio::sync::Semaphore;

/// What the effects of a test noted, in order.
#[derive(Clone, Default)]
struct Notes(Arc<Mutex<Vec<(u32, u32)>>>);

impl Notes {
    fn note(&self, page: u32, tick: u32) {
        self.0.lock().unwrap().push((page, tick));
    }

    async fn become_these(&self, noted: &[(u32, u32)]) {
        until(|| *self.0.lock().unwrap() == noted).await;
    }
}

async fn until_live(nodes: usize) {
    while lithia::testing::live_nodes().await != nodes {
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }
}

/// A page's body makes an effect on a clock outside it: the effect lives on as the page goes, and goes with the clock.
#[lithia::test]
async fn an_effect_lives_on_with_its_parent_once_its_maker_is_culled() {
    let base: usize = lithia::testing::live_nodes().await;
    let notes: Notes = Notes::default();
    let page: SourceHandle<u32> = node!(1);
    let tick: SourceHandle<u32> = node!(10);
    let sees: Notes = notes.clone();
    node!(|page| {
        let (shown, sees): (u32, Notes) = (*page.get(), sees.clone());
        node!(|tick| sees.note(*shown, *tick.get()));
    });
    notes.become_these(&[(1, 10)]).await;
    drop(page);
    until_live(base + 2).await;
    tick.set(11);
    notes.become_these(&[(1, 10), (1, 11)]).await;
    drop(tick);
    until_live(base).await;
}

/// The same page runs again instead: its new run's effect takes the place of the one before.
#[lithia::test]
async fn an_effect_is_replaced_as_its_maker_runs_again() {
    let notes: Notes = Notes::default();
    let page: SourceHandle<u32> = node!(1);
    let tick: SourceHandle<u32> = node!(10);
    let sees: Notes = notes.clone();
    node!(|page| {
        let (shown, sees): (u32, Notes) = (*page.get(), sees.clone());
        node!(|tick| sees.note(*shown, *tick.get()));
    });
    notes.become_these(&[(1, 10)]).await;
    page.set(2);
    notes.become_these(&[(1, 10), (2, 10)]).await;
    tick.set(11);
    notes.become_these(&[(1, 10), (2, 10), (2, 11)]).await;
}

/// What a node had yet to give goes with it as its maker runs again, and so does what only read that node.
#[lithia::test]
async fn a_node_at_work_goes_at_once_as_its_maker_runs_again() {
    let base: usize = lithia::testing::live_nodes().await;
    let page: SourceHandle<u32> = node!(1);
    let made: Arc<Mutex<Option<SourceHandle<u32>>>> = Arc::default();
    let gives: Arc<Mutex<Option<SourceHandle<u32>>>> = made.clone();
    node!(|page| {
        let shown: u32 = *page.get();
        let slow: SourceHandle<u32> = node!(async {
            std::future::pending::<()>().await;
            *shown
        });
        *gives.lock().unwrap() = Some(slow);
    });
    until(|| made.lock().unwrap().is_some()).await;
    let slow: SourceHandle<u32> = made.lock().unwrap().take().unwrap();
    node!(|slow| _ = *slow.get());
    drop(slow);
    assert_eq!(lithia::testing::live_nodes().await, base + 4);
    page.set(2);
    until(|| made.lock().unwrap().take().is_some()).await;
    assert_eq!(lithia::testing::live_nodes().await, base + 3, "the page, its maker, and what that made last");
}

/// A page disposed of leaves its effect behind as one that is culled does.
#[lithia::test]
async fn an_effect_lives_on_once_its_maker_is_disposed_of() {
    let notes: Notes = Notes::default();
    let page: SourceHandle<u32> = node!(1);
    let tick: SourceHandle<u32> = node!(10);
    let sees: Notes = notes.clone();
    let shows = node!(|page| {
        let (shown, sees): (u32, Notes) = (*page.get(), sees.clone());
        node!(|tick| sees.note(*shown, *tick.get()));
        shown
    });
    notes.become_these(&[(1, 10)]).await;
    dispose(&shows);
    tick.set(11);
    notes.become_these(&[(1, 10), (1, 11)]).await;
}

/// A block nobody holds runs to its end, and what it made lives on.
#[lithia::test]
async fn what_a_block_that_nobody_holds_made_lives_on() {
    let base: usize = lithia::testing::live_nodes().await;
    let gate: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    let notes: Notes = Notes::default();
    let tick: SourceHandle<u32> = node!(10);
    let (opens, sees): (Arc<Semaphore>, Notes) = (gate.clone(), notes.clone());
    drop(node!(async {
        let shown: u32 = *tick.get();
        opens.acquire().await.unwrap().forget();
        node!(|tick| sees.note(*shown, *tick.get()));
    }));
    gate.add_permits(1);
    notes.become_these(&[(10, 10)]).await;
    until_live(base + 2).await;
    tick.set(11);
    notes.become_these(&[(10, 10), (10, 11)]).await;
}

/// The effect of a page is at work as the page goes: it ends its run.
#[lithia::test]
async fn a_run_under_way_goes_on_as_its_maker_goes() {
    let base: usize = lithia::testing::live_nodes().await;
    let gate: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    let started: Arc<Semaphore> = Arc::new(Semaphore::new(0));
    let notes: Notes = Notes::default();
    let page: SourceHandle<u32> = node!(1);
    let (opens, starts, sees): (Arc<Semaphore>, Arc<Semaphore>, Notes) = (gate.clone(), started.clone(), notes.clone());
    node!(|page| {
        let shown: u32 = *page.get();
        let (opens, starts, sees): (Arc<Semaphore>, Arc<Semaphore>, Notes) =
            (opens.clone(), starts.clone(), sees.clone());
        node!(async {
            starts.add_permits(1);
            opens.acquire().await.unwrap().forget();
            sees.note(*shown, 0);
        });
    });
    started.acquire().await.unwrap().forget();
    drop(page);
    until_live(base + 1).await;
    gate.add_permits(1);
    notes.become_these(&[(1, 0)]).await;
    until_live(base).await;
}

/// How the page of a `route`, and the effect it makes, are declared.
#[derive(Clone, Copy)]
enum Declared {
    AsWritten,
    WithAScopedEffect,
    WithAKeyedPage,
}

/// A new `route` replaces its page, a maker that is gone: its effect stays, one more for each `route`. A scoped effect
/// goes with the page that holds it, and a keyed page isn't replaced: it runs again, and so replaces its effect.
#[lithia::test]
async fn the_effect_of_a_replaced_page_stays_unless_it_is_scoped_or_the_page_is_keyed() {
    for (declared, more_nodes, noted) in [
        (Declared::AsWritten, 1, vec![(1, 10), (1, 11), (2, 10), (2, 11)]),
        (Declared::WithAScopedEffect, 0, vec![(1, 10), (2, 10), (2, 11)]),
        (Declared::WithAKeyedPage, 0, vec![(1, 10), (2, 10), (2, 11)]),
    ] {
        let notes: Notes = Notes::default();
        let (route, page, tick): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
            (node!(1), node!(0), node!(10));
        let runs: Arc<Mutex<u32>> = Arc::default();
        let (sees, counts): (Notes, Arc<Mutex<u32>>) = (notes.clone(), runs.clone());
        node!(|route| {
            let (shown, sees): (u32, Notes) = (*route.get(), sees.clone());
            match declared {
                Declared::AsWritten => {
                    node!(|page| {
                        let (_, sees): (u32, Notes) = (*page.get(), sees.clone());
                        node!(|tick| sees.note(*shown, *tick.get()));
                    });
                }
                Declared::WithAScopedEffect => {
                    node!(|page| {
                        let (_, sees): (u32, Notes) = (*page.get(), sees.clone());
                        Some(node!(|tick| sees.note(*shown, *tick.get())).scoped())
                    });
                }
                Declared::WithAKeyedPage => {
                    node!(|page| {
                        let (_, sees): (u32, Notes) = (*page.get(), sees.clone());
                        node!(|tick| sees.note(*shown, *tick.get()));
                    }, { key: () });
                }
            }
            *counts.lock().unwrap() += 1;
        });
        notes.become_these(&[(1, 10)]).await;
        let nodes: usize = lithia::testing::live_nodes().await;
        route.set(2);
        until(|| *runs.lock().unwrap() == 2).await;
        until(|| notes.0.lock().unwrap().iter().any(|(shown, _): &(u32, u32)| *shown == 2)).await;
        until_live(nodes + more_nodes).await;
        tick.set(11);
        until(|| {
            let mut so_far: Vec<(u32, u32)> = notes.0.lock().unwrap().clone();
            so_far.sort_unstable();
            so_far == noted
        })
        .await;
    }
}

/// Notes `shown` and `tick`, then waits until `opens` lets it through.
async fn note_until(sees: Notes, opens: Arc<Semaphore>, shown: u32, tick: u32) {
    sees.note(shown, tick);
    let _permit = opens.acquire().await;
}

/// A page makes an effect on a price and a clock, with a key or without, and the scoped price goes: what the effect noted as the
/// clock ticked, the page ran again and it ticked once more. The price goes while the page is let go of, if `without_page`.
async fn noted_once_the_price_is_gone(is_keyed: bool, is_at_work: bool, without_page: bool) -> Vec<(u32, u32)> {
    let (notes, gate): (Notes, Arc<Semaphore>) = (Notes::default(), Arc::new(Semaphore::new(usize::from(!is_at_work))));
    let (price, tick, route, back): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>, SourceHandle<bool>) =
        (node!(5).scoped(), node!(10), node!(1), node!(false));
    let (sees, opens): (Notes, Arc<Semaphore>) = (notes.clone(), gate.clone());
    let page: DerivedHandle<()> = node!(|route| {
        let (shown, sees, opens): (u32, Notes, Arc<Semaphore>) = (*route.get(), sees.clone(), opens.clone());
        if *is_keyed {
            node!(async |price, tick| note_until(sees.clone(), opens.clone(), *shown, *tick.get()).await, { key: 0u8 });
        } else {
            node!(async |price, tick| note_until(sees.clone(), opens.clone(), *shown, *tick.get()).await);
        }
    })
    .scoped();
    let taken_up: Arc<Mutex<Option<DerivedHandle<()>>>> = Arc::new(Mutex::new(Some(page.clone())));
    let takes_up: Arc<Mutex<Option<DerivedHandle<()>>>> = taken_up.clone();
    node!(|back| {
        if *back.get() {
            *takes_up.lock().unwrap() = Some(page.clone());
        }
    });
    notes.become_these(&[(1, 10)]).await;
    drop(page);
    let nodes: usize = lithia::testing::live_nodes().await;
    if without_page {
        *taken_up.lock().unwrap() = None;
        lithia::flush().await;
    }
    drop(price);
    lithia::flush().await;
    gate.add_permits(1);
    if is_at_work {
        until_live(nodes - 1).await;
    }
    back.set(true);
    lithia::flush().await;
    tick.set(11);
    lithia::flush().await;
    route.set(2);
    until(|| notes.0.lock().unwrap().last().is_some_and(|(shown, _): &(u32, u32)| *shown == 2)).await;
    lithia::flush().await;
    tick.set(12);
    lithia::flush().await;
    notes.0.lock().unwrap().clone()
}

/// A node at rest whose scoped parent goes is culled, though the page that made it lives on; the page's next run makes it anew,
/// for one run.
#[lithia::test]
async fn an_effect_at_rest_goes_with_its_scoped_parent_though_its_maker_lives() {
    for is_keyed in [false, true] {
        assert_eq!(noted_once_the_price_is_gone(is_keyed, false, false).await, [(1, 10), (2, 11)], "keyed: {is_keyed}");
    }
}

/// So is one at work, once it has ended: its key finds nothing that is over.
#[lithia::test]
async fn an_effect_at_work_as_its_scoped_parent_goes_is_made_anew_by_its_maker() {
    for is_keyed in [false, true] {
        assert_eq!(noted_once_the_price_is_gone(is_keyed, true, false).await, [(1, 10), (2, 11)], "keyed: {is_keyed}");
    }
}

/// A page that was let go of comes back without the node whose scoped parent went meanwhile, and makes it anew as it runs.
#[lithia::test]
async fn an_effect_whose_scoped_parent_went_while_its_maker_was_gone_does_not_come_back() {
    for is_keyed in [false, true] {
        assert_eq!(noted_once_the_price_is_gone(is_keyed, false, true).await, [(1, 10), (2, 11)], "keyed: {is_keyed}");
    }
}

/// A node that a page made and handed out goes on for its handle as its scoped parent goes; one that only a reader of its state
/// holds is a constant.
#[lithia::test]
async fn a_node_a_page_handed_out_lives_for_its_handle_alone_once_its_scoped_parent_goes() {
    let (price, tick, page): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
        (node!(5).scoped(), node!(10), node!(1));
    let handed_out: Arc<Mutex<Option<DerivedHandle<u32>>>> = Arc::default();
    let hands_out: Arc<Mutex<Option<DerivedHandle<u32>>>> = handed_out.clone();
    node!(|page| {
        let _: u32 = *page.get();
        let total: DerivedHandle<u32> = node!(|price, tick| *price.get() + *tick.get());
        *hands_out.lock().unwrap() = Some(total);
    });
    until(|| handed_out.lock().unwrap().is_some()).await;
    let total: DerivedHandle<u32> = handed_out.lock().unwrap().take().unwrap();
    lithia::flush().await;
    drop(price);
    lithia::flush().await;
    tick.set(11);
    lithia::flush().await;
    assert_eq!(*total.get(), 16);
    let state: StateReader = total.node.state();
    drop(total);
    lithia::flush().await;
    let (kept, before): (StateReader, usize) = (state.clone(), lithia::testing::live_nodes().await);
    tick.set(12);
    lithia::flush().await;
    assert_eq!(*kept.get(), State::Ready);
    drop((kept, state));
    until_live(before - 1).await;
}

/// What a page made is let go of with it, and comes back with it: the page need not run again for it.
#[lithia::test]
async fn what_a_page_made_is_there_when_a_captured_handle_takes_the_page_up_again() {
    let base: usize = lithia::testing::live_nodes().await;
    let (go, input): (SourceHandle<u32>, SourceHandle<u32>) = (node!(0), node!(1));
    let page: DerivedHandle<()> = node!(|input| {
        let _: u32 = *input.get();
        node!(|input| drop(input.get()));
    });
    let taken_up: Arc<Mutex<Option<DerivedHandle<()>>>> = Arc::default();
    let takes_up: DerivedHandle<()> = node!(|go| {
        if *go.get() > 0 {
            *taken_up.lock().unwrap() = Some(page.clone());
        }
    })
    .scoped();
    lithia::flush().await;
    drop((page, input));
    until_live(base + 5).await;
    go.set(1);
    lithia::flush().await;
    assert!(taken_up.lock().unwrap().is_some());
    until_live(base + 5).await;
    drop((takes_up, taken_up, go));
    until_live(base).await;
}
