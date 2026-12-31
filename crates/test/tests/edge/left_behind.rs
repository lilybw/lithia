// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a body made is a node like any other once its maker is gone, and is replaced as its maker runs again (spec §7.2, §10.1).

use std::sync::{Arc, Mutex};

use lithia::{SourceHandle, dispose, node};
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
