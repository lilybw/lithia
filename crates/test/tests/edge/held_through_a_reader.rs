// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A node is held by a handle on it or on a node that reads it, and nothing else holds one (spec §10.1).

use std::any::Any;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Barrier, Mutex, OnceLock};

use lithia::{DerivedHandle, SourceHandle, dispose, node};
use lithia_test::until;
use tokio::sync::Semaphore;

/// How a clock comes to live while it is held: scoped, or replaced as its maker runs again.
#[derive(Clone, Copy, Debug, PartialEq)]
enum LivesWhileHeld {
    Scoped,
    Replaced,
}

/// What outside is attached to a clock as its own handle goes.
#[derive(Clone, Copy, Debug)]
enum Attached {
    Handle,
    HeldReader,
    HeldEndOfAChain,
    Nothing,
    UnheldEffect,
    SlowUnheldReader,
    HeldBodyThatPeeks,
}

/// Lets a clock's ticks through one by one, and counts them; the clock's body holds a clone until it is dropped.
#[derive(Clone)]
struct Ticks {
    gate: Arc<Semaphore>,
    given: Arc<AtomicU32>,
}

impl Ticks {
    fn new() -> Ticks {
        Ticks { gate: Arc::new(Semaphore::new(0)), given: Arc::default() }
    }

    /// A clock that ticks as the gate lets it.
    fn clock(&self) -> SourceHandle<u32> {
        let ticks: Ticks = self.clone();
        node!(async move {
            loop {
                ticks.gate.acquire().await.unwrap().forget();
                emit { node: ticks.given.fetch_add(1, Ordering::Relaxed) + 1 };
            }
        })
    }

    async fn go_on(&self) {
        for _ in 0..3 {
            let before: u32 = self.given.load(Ordering::Relaxed);
            self.gate.add_permits(1);
            until(|| self.given.load(Ordering::Relaxed) > before).await;
            lithia::flush().await;
        }
    }

    async fn end(self) {
        until(|| Arc::strong_count(&self.gate) == 1).await;
    }
}

/// A clock that lives while it is held, its handle let go of with `attached` in place; what is returned holds the rest.
async fn let_go_of_a_clock(ticks: &Ticks, lives: LivesWhileHeld, attached: Attached) -> Vec<Box<dyn Any + Send>> {
    let mut held: Vec<Box<dyn Any + Send>> = Vec::new();
    let clock: SourceHandle<u32> = match lives {
        LivesWhileHeld::Scoped => ticks.clock().scoped(),
        LivesWhileHeld::Replaced => {
            let page: SourceHandle<u32> = node!(1);
            let made: Arc<Mutex<Option<SourceHandle<u32>>>> = Arc::default();
            // Given away by the first run: the maker, which is held, keeps none.
            let for_the_clock: Arc<Mutex<Option<Ticks>>> = Arc::new(Mutex::new(Some(ticks.clone())));
            let first: Arc<Mutex<Option<SourceHandle<u32>>>> = made.clone();
            held.push(Box::new(node!(|page| {
                let _: u32 = *page.get();
                if let Some(ticks) = for_the_clock.lock().unwrap().take() {
                    *first.lock().unwrap() = Some(ticks.clock());
                }
            })));
            until(|| made.lock().unwrap().is_some()).await;
            held.push(Box::new(page));
            made.lock().unwrap().take().unwrap()
        }
    };
    ticks.go_on().await;
    match attached {
        Attached::Nothing => {}
        Attached::Handle => held.push(Box::new(clock.clone())),
        Attached::HeldReader => held.push(Box::new(node!(|clock| *clock.get()))),
        Attached::HeldEndOfAChain => {
            let doubled: DerivedHandle<u32> = node!(|clock| *clock.get() * 2);
            held.push(Box::new(node!(|doubled| *doubled.get() + 1)));
        }
        Attached::UnheldEffect => {
            node!(|clock| drop(clock.get()));
        }
        Attached::SlowUnheldReader => {
            let begun: Arc<Semaphore> = Arc::new(Semaphore::new(0));
            let begins: Arc<Semaphore> = begun.clone();
            node!(|clock| {
                let _: u32 = *clock.get();
                begins.add_permits(1);
                std::future::pending::<()>().await;
            });
            begun.acquire().await.unwrap().forget();
        }
        Attached::HeldBodyThatPeeks => {
            let go: SourceHandle<u32> = node!(0);
            held.push(Box::new(node!(|go| *go.get() + *clock.get())));
            held.push(Box::new(go));
        }
    }
    lithia::flush().await;
    drop(clock);
    if let Some(page) = held.get(1).and_then(|page: &Box<dyn Any + Send>| page.downcast_ref::<SourceHandle<u32>>())
        && lives == LivesWhileHeld::Replaced
    {
        page.set(2);
    }
    lithia::flush().await;
    held
}

#[lithia::test]
async fn a_clock_goes_on_while_it_or_what_reads_it_is_held() {
    for lives in [LivesWhileHeld::Scoped, LivesWhileHeld::Replaced] {
        for attached in [Attached::Handle, Attached::HeldReader, Attached::HeldEndOfAChain] {
            println!("{lives:?}, {attached:?}");
            let ticks: Ticks = Ticks::new();
            let held: Vec<Box<dyn Any + Send>> = let_go_of_a_clock(&ticks, lives, attached).await;
            ticks.go_on().await;
            drop(held);
            ticks.end().await;
        }
    }
}

#[lithia::test]
async fn nothing_but_a_handle_holds_a_clock() {
    for lives in [LivesWhileHeld::Scoped, LivesWhileHeld::Replaced] {
        for attached in
            [Attached::Nothing, Attached::UnheldEffect, Attached::SlowUnheldReader, Attached::HeldBodyThatPeeks]
        {
            println!("{lives:?}, {attached:?}");
            let ticks: Ticks = Ticks::new();
            let _held: Vec<Box<dyn Any + Send>> = let_go_of_a_clock(&ticks, lives, attached).await;
            ticks.end().await;
        }
    }
}

/// A node disposed of reads nothing any more, so it holds nothing, whoever has a handle on it.
#[lithia::test]
async fn a_clock_ends_as_its_held_reader_is_disposed_of() {
    let ticks: Ticks = Ticks::new();
    let clock: SourceHandle<u32> = ticks.clock().scoped();
    let total: DerivedHandle<u32> = node!(|clock| *clock.get());
    // It reads the clock, and keeps it in memory by that, but holds nothing.
    node!(|clock| drop(clock.get()));
    drop(clock);
    ticks.go_on().await;
    dispose(&total);
    ticks.end().await;
}

/// A constant reads nothing any more, so what it read ends with its own last handle, and what else reads that ends with it.
#[lithia::test]
async fn a_held_constant_holds_nothing_it_read() {
    let (config, rates): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(1));
    let price: DerivedHandle<u32> = node!(|config| *config.get());
    price.node.scope();
    let total: DerivedHandle<u32> = node!(|price| *price.get());
    let captured: Arc<()> = Arc::default();
    node!(|price, rates| drop((captured.clone(), price.get(), rates.get())));
    lithia::flush().await;
    dispose(&config);
    lithia::flush().await;
    drop(price);
    until(|| Arc::strong_count(&captured) == 1).await;
    drop(total);
}

/// A clock whose maker is disposed of is a node like any other: it ends with its next emission, though a reader is held.
#[lithia::test]
async fn a_clock_whose_maker_is_disposed_of_ends_with_its_next_emission_for_a_held_reader_too() {
    let ticks: Ticks = Ticks::new();
    let made: Arc<Mutex<Option<SourceHandle<u32>>>> = Arc::default();
    let (makes, clock): (Arc<Mutex<Option<SourceHandle<u32>>>>, Ticks) = (made.clone(), ticks.clone());
    let page: SourceHandle<u32> = node!(1);
    let block: DerivedHandle<()> = node!(|page| {
        let _: u32 = *page.get();
        *makes.lock().unwrap() = Some(clock.clock());
    });
    drop(clock);
    until(|| made.lock().unwrap().is_some()).await;
    let tick: SourceHandle<u32> = made.lock().unwrap().take().unwrap();
    let total: DerivedHandle<u32> = node!(|tick| *tick.get());
    drop(tick);
    lithia::flush().await;
    dispose(&block);
    drop(block);
    lithia::flush().await;
    ticks.gate.add_permits(1);
    until(|| Arc::strong_count(&ticks.gate) == 1).await;
    lithia::flush().await;
    assert_eq!((*total.get(), ticks.given.load(Ordering::Relaxed)), (1, 1));
}

/// A loop nobody holds ends with the source it reads, though another reader of that source is held beside it.
#[lithia::test]
async fn a_loop_ends_with_its_source_though_another_reader_of_it_is_held() {
    let (gate, given): (Arc<Semaphore>, Arc<AtomicU32>) = (Arc::new(Semaphore::new(0)), Arc::default());
    let (opens, gives): (Arc<Semaphore>, Arc<AtomicU32>) = (gate.clone(), given.clone());
    let config: SourceHandle<u32> = node!(1);
    node!(async |config| {
        let from: u32 = *config.get();
        loop {
            opens.acquire().await.unwrap().forget();
            emit { node: from + gives.fetch_add(1, Ordering::Relaxed) };
        }
    });
    drop(opens);
    let _total: DerivedHandle<u32> = node!(|config| *config.get());
    gate.add_permits(1);
    until(|| given.load(Ordering::Relaxed) == 1).await;
    lithia::flush().await;
    drop(config);
    lithia::flush().await;
    gate.add_permits(1);
    until(|| Arc::strong_count(&gate) == 1).await;
    assert_eq!(given.load(Ordering::Relaxed), 2);
}

/// A save goes on for a reader that is held, and what it writes reaches the effect on it: its edges count while it lives.
#[lithia::test]
async fn what_a_save_held_through_its_reader_writes_reaches_the_effect_on_it() {
    for (is_scoped, is_replaced) in [(false, false), (true, false), (false, true)] {
        println!("scoped {is_scoped}, replaced {is_replaced}");
        let (seen, answer): (Arc<AtomicU32>, Arc<Semaphore>) = (Arc::default(), Arc::new(Semaphore::new(0)));
        let (sees, answers): (Arc<AtomicU32>, Arc<Semaphore>) = (seen.clone(), answer.clone());
        let total: SourceHandle<u32> = node!(1);
        node!(|total| sees.store(*total.get(), Ordering::Relaxed));
        let open: SourceHandle<Option<SourceHandle<u32>>> = node!(Some(total));
        let made: Arc<Mutex<Option<SourceHandle<u32>>>> = Arc::default();
        let makes: Arc<Mutex<Option<SourceHandle<u32>>>> = made.clone();
        let _page: DerivedHandle<()> = node!(|open| {
            let Some(total) = (*open.get()).clone() else { return };
            let answers: Arc<Semaphore> = answers.clone();
            let save: SourceHandle<u32> = node!(async {
                answers.acquire().await.unwrap().forget();
                total.set(9);
                0
            });
            *makes.lock().unwrap() = Some(if *is_scoped { save.scoped() } else { save });
        });
        until(|| made.lock().unwrap().is_some()).await;
        let save: SourceHandle<u32> = made.lock().unwrap().take().unwrap();
        let _reads: DerivedHandle<u32> = node!(|save| *save.get());
        drop(save);
        lithia::flush().await;
        if is_replaced {
            open.set(None);
        }
        lithia::flush().await;
        answer.add_permits(1);
        until(|| seen.load(Ordering::Relaxed) == 9).await;
    }
}

/// A node disposed of in the middle of a run holds up what that run may write until its body is gone, and no longer
/// (spec §10.4).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn what_a_run_writes_after_its_node_was_disposed_of_reaches_the_effect_on_it() {
    let nodes: usize = lithia::testing::live_nodes().await;
    let (seen, at_work): (Arc<AtomicU32>, Arc<Semaphore>) = (Arc::default(), Arc::new(Semaphore::new(0)));
    let (sees, begins): (Arc<AtomicU32>, Arc<Semaphore>) = (seen.clone(), at_work.clone());
    let goes_on: Arc<Barrier> = Arc::new(Barrier::new(2));
    let waits: Arc<Barrier> = goes_on.clone();
    let total: SourceHandle<u32> = node!(1);
    node!(|total| sees.store(*total.get(), Ordering::Relaxed));
    let start: SourceHandle<u32> = node!(0);
    let save: DerivedHandle<()> = node!(|start| {
        let _ = start.get();
        begins.add_permits(1);
        waits.wait();
        total.set(9);
    });
    at_work.acquire().await.unwrap().forget();
    drop((start, total));
    dispose(&save);
    goes_on.wait();
    until(|| seen.load(Ordering::Relaxed) == 9).await;
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, nodes);
}

/// A body that disposes of its own node holds up what it may write until it returns, and no longer, though it runs where its
/// parent's run ends and a handle stays on the node (spec §10.4, §11.4).
#[lithia::test]
async fn a_body_that_disposes_of_its_own_node_lets_go_of_what_it_writes_as_it_returns() {
    let (own, on_total): (Arc<OnceLock<DerivedHandle<()>>>, Arc<()>) = Default::default();
    let (finds_own, captured): (Arc<OnceLock<DerivedHandle<()>>>, Arc<()>) = (own.clone(), on_total.clone());
    let total: SourceHandle<u32> = node!(1);
    node!(|total| drop((captured.clone(), total.get())));
    let source: SourceHandle<u32> = node!(0);
    let doubled: DerivedHandle<u32> = node!(|source| *source.get() * 2);
    let save: DerivedHandle<()> = node!(|doubled| {
        total.set(*doubled.get());
        finds_own.get().into_iter().for_each(dispose);
    });
    drop((captured, total));
    lithia::flush().await;
    own.set(save).unwrap();
    source.set(1);
    until(|| Arc::strong_count(&on_total) == 1).await;
}

/// Clones the handle in its slot as it drops, and notes what that reads.
#[derive(Default)]
struct ClonesAsItDrops {
    handle: OnceLock<DerivedHandle<u32>>,
    read: AtomicU32,
}

/// The value of a node that reads the one in the slot.
#[derive(Default)]
struct ValueOfAReader(Arc<ClonesAsItDrops>);

impl Drop for ValueOfAReader {
    fn drop(&mut self) {
        if let Some(handle) = self.0.handle.get().cloned() {
            self.0.read.store(*handle.get(), Ordering::SeqCst);
        }
    }
}

/// A scoped node ends, and frees a reader whose value clones a handle on it as it drops.
async fn end_a_node_whose_reader_clones_its_handle() {
    let s: SourceHandle<u32> = node!(1);
    let x: DerivedHandle<u32> = node!(|s| *s.get()).scoped();
    let lent: Arc<ClonesAsItDrops> = Arc::default();
    let clones: Arc<ClonesAsItDrops> = lent.clone();
    let _ = node!(|x| {
        let _ = x.get();
        Arc::new(ValueOfAReader(clones.clone()))
    });
    lithia::flush().await;
    // A handle an async block holds, and lends, anchors nothing: its clone does.
    let (slot, held): (Arc<ClonesAsItDrops>, DerivedHandle<u32>) = (lent.clone(), x.clone());
    let _lender: SourceHandle<u32> = node!(async move {
        let _ = slot.handle.set(held);
        std::future::pending::<u32>().await
    });
    until(|| lent.handle.get().is_some()).await;
    drop(x);
    until(|| lent.read.load(Ordering::SeqCst) == 1).await;
}

#[test]
fn a_value_freed_as_a_node_ends_may_clone_a_handle_on_it() {
    let (done, ended): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) = std::sync::mpsc::channel();
    // A thread that waits for itself never ends: the test then fails and leaves it behind.
    std::thread::spawn(move || {
        let runtime: tokio::runtime::Runtime =
            tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        runtime.block_on(end_a_node_whose_reader_clones_its_handle());
        let _ = done.send(());
    });
    ended.recv_timeout(std::time::Duration::from_secs(20)).expect("the thread that ends the node waits for itself");
}
