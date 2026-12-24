// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Async bodies, their emits and supersession (spec §3.7, §7.3, §8).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use lithia::{Changes, DerivedHandle, SourceHandle, State, node};
use tokio::sync::mpsc;

#[lithia::test]
async fn rapid_input_supersedes_async_runs_and_settles_on_the_last() {
    let input: SourceHandle<u32> = node!(0);
    let completed: SourceHandle<u32> = node!(0);
    let slow: DerivedHandle<u32> = node!(async |input| {
        let value: u32 = *input.get();
        tokio::time::sleep(Duration::from_millis(5)).await;
        completed.update(|n: &u32| n + 1);
        value * 2
    });
    for value in 1..=20u32 {
        input.set(value);
        lithia::flush().await;
    }
    lithia::testing::settled(&input).await;
    assert_eq!(*slow.get(), 40);
    assert!(*completed.get() < 21, "superseded runs were aborted: {}", *completed.get());
}

#[lithia::test]
async fn a_derived_rerun_replaces_a_run_that_keeps_emitting() {
    let base: SourceHandle<u32> = node!(1);
    let ticks = node!(async |base| tick {
        let mut i: u32 = 0;
        loop {
            i += 1;
            emit { tick: *base.get() * 1000 + i };
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    });
    let mut stream: Changes<u32> = ticks.tick.changes();
    while let Some(value) = stream.next().await {
        if value.as_ref() > &1002 {
            break;
        }
    }
    base.set(2);
    lithia::flush().await;
    while let Some(value) = stream.next().await {
        if *value > 2001 {
            break;
        }
    }
    let value: u32 = *ticks.tick.get();
    assert!((2000..3000).contains(&value), "only the new run emits: {value}");
    lithia::dispose(&ticks);
}

/// A feed's emits in its later polls reach the readers of its output, though those polls write nothing else
/// (spec §3.7 rule 2).
#[lithia::test]
async fn a_feeds_later_emits_reach_the_readers_of_its_output() {
    let counter = node!((count) async {
        for i in 1..=5u32 {
            tokio::task::yield_now().await;
            emit { count: i };
        }
        std::future::pending::<()>().await;
    });
    let seen: SourceHandle<u32> = node!(0);
    let _max: DerivedHandle<()> =
        node!(|counter.count| seen.update(|most: &u32| most.max(&*counter.count.get()).to_owned()));
    lithia_test::until(|| *seen.get() == 5).await;
    assert_eq!(*counter.count.get(), 5);
    assert!(counter.count.node.state().get() == State::Ready);
    lithia::dispose(&counter);
}

#[lithia::test]
async fn a_stream_becomes_a_node_through_a_move_block() {
    let (tx, mut rx): (mpsc::Sender<u32>, mpsc::Receiver<u32>) = mpsc::channel(8);
    let fed = node!((latest) async move {
        while let Some(x) = rx.recv().await {
            emit { latest: x };
        }
    });
    for x in [3u32, 1, 4] {
        tx.send(x).await.unwrap();
    }
    drop(tx);
    lithia::testing::settled(&fed).await;
    assert_eq!(*fed.latest.get(), 4);
}

#[lithia::test]
async fn a_pending_parent_never_blocks_its_children() {
    let gate: SourceHandle<u32> = node!(0);
    let never: DerivedHandle<u32> = node!(
        async |gate| {
            let _ = *gate.get();
            std::future::pending::<()>().await;
            1
        },
        { init: 7 },
    );
    let child: DerivedHandle<u32> = node!(|never| *never.get() + 1);
    lithia::flush().await;
    assert!(never.node.state().get() == State::Pending);
    assert_eq!(*child.get(), 8, "the child ran on the prior value");
    lithia::dispose(&never);
}

#[lithia::test]
async fn settled_follows_a_write_along_an_edge() {
    let input: SourceHandle<u32> = node!(0);
    let mirror: SourceHandle<u32> = node!(0);
    let _writer: DerivedHandle<()> = node!(|input| mirror.set(*input.get()));
    let slow: DerivedHandle<u32> = node!(async |mirror| {
        let value: u32 = *mirror.get();
        tokio::time::sleep(Duration::from_millis(30)).await;
        value
    });
    lithia::testing::settled(&slow).await;
    input.set(5);
    // `slow` is downstream of a node the writer writes, not of `input`.
    lithia::testing::settled(&input).await;
    assert_eq!(*slow.get(), 5);
}

#[lithia::test]
async fn settled_follows_a_write_through_a_handle_read_from_a_value() {
    let input: SourceHandle<u32> = node!(0);
    let mirror: SourceHandle<u32> = node!(0);
    let slot: SourceHandle<Option<SourceHandle<u32>>> = node!(Some(mirror.clone()));
    let _writer: DerivedHandle<()> = node!(|input, slot| {
        if let Some(target) = &*slot.get() {
            target.set(*input.get());
        }
    });
    let slow: DerivedHandle<u32> = node!(async |mirror| {
        let value: u32 = *mirror.get();
        tokio::time::sleep(Duration::from_millis(30)).await;
        value
    });
    lithia::testing::settled(&slow).await;
    input.set(5);
    // The writer has no edge to `mirror`: its run noted the write.
    lithia::testing::settled(&input).await;
    assert_eq!(*slow.get(), 5);
}

#[lithia::test]
async fn an_async_node_makes_progress_under_fast_input() {
    let input: SourceHandle<u32> = node!(0);
    let slow: DerivedHandle<u32> = node!(async |input| {
        let value: u32 = *input.get();
        tokio::time::sleep(Duration::from_millis(8)).await;
        value
    });
    let mut published: Vec<u32> = Vec::new();
    for value in 1..=40u32 {
        input.set(value);
        lithia::flush().await;
        tokio::time::sleep(Duration::from_millis(2)).await;
        published.push(*slow.get());
    }
    // A run that replaced another finishes before new input replaces it, so values come through
    // while input keeps outpacing the body.
    published.dedup();
    assert!(published.len() > 2, "{published:?}");
    lithia::testing::settled(&slow).await;
    assert_eq!(*slow.get(), 40);
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_write_outlives_the_panic_of_the_block_it_stopped() {
    let started: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
    let flag: Arc<AtomicBool> = started.clone();
    let fed: SourceHandle<u32> = node!(async move {
        tokio::task::yield_now().await;
        flag.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(200));
        panic!("the stopped block panics");
    });
    while !started.load(Ordering::SeqCst) {
        tokio::task::yield_now().await;
    }
    fed.set(5); // stops the block in the middle of its poll
    tokio::time::sleep(Duration::from_millis(400)).await;
    lithia::flush().await;
    assert_eq!(*fed.get(), 5);
    assert_eq!(fed.node.state().get(), State::Ready);
}

#[lithia::test]
async fn a_failure_after_the_first_suspension_reaches_strict_children() {
    let input: SourceHandle<i32> = node!(1);
    let slow: DerivedHandle<i32> = node!(async |input| {
        let value: i32 = *input.get();
        tokio::time::sleep(Duration::from_millis(5)).await;
        assert!(value != 0, "the poll after the release fails");
        value
    });
    let strict: DerivedHandle<i32> = node!(|slow| *slow.get() + 1, { resilience: NONE });
    let partial: DerivedHandle<i32> = node!(|slow, strict| *slow.get() + *strict.get(), { resilience: PARTIAL });
    let lenient: DerivedHandle<i32> = node!(|slow| *slow.get() + 2);
    lithia::testing::settled(&slow).await;
    input.set(0);
    lithia::testing::settled(&slow).await;
    lithia::flush().await;
    assert!(slow.node.state().get() == State::Failed);
    assert!(strict.node.state().get() == State::Failed, "the late failure reached the strict child");
    assert!(partial.node.state().get() == State::Failed, "and then the child failing through both");
    assert!(lenient.node.state().get() == State::Ready);

    input.set(2);
    lithia::testing::settled(&slow).await;
    lithia::flush().await;
    assert_eq!((*strict.get(), *partial.get()), (3, 5));
    assert!(strict.node.state().get() == State::Ready);
}

#[lithia::test]
async fn a_host_failing_after_an_emit_fails_its_strict_children() {
    let input: SourceHandle<u32> = node!(1);
    let items = node!(async |input| item {
        let value: u32 = *input.get();
        emit { item: value };
        tokio::time::sleep(Duration::from_millis(5)).await;
        assert!(value != 0, "the poll after the emit fails");
    });
    let strict: DerivedHandle<u32> = node!(|items.item| *items.item.get() + 1, { resilience: NONE });
    lithia::testing::settled(&items).await;
    input.set(0);
    lithia::testing::settled(&items).await;
    lithia::flush().await;
    assert!(items.node.state().get() == State::Failed);
    assert!(strict.node.state().get() == State::Failed);
}
