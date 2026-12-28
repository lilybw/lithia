// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Derived bodies that are async without `async |…|`: one that awaits, an async block, and one whose value is a
//! future, each run as an async body is; and a future kept as the value in parentheses (spec §3.1, §8).

use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use lithia::{Changes, DerivedHandle, Ref, SourceHandle, State, node};
use tokio::sync::Notify;

/// `value` once `gate` lets it through; its future owns what it uses.
async fn after(gate: Arc<Notify>, value: u32) -> u32 {
    gate.notified().await;
    value
}

/// The value `id` names, at once, as a future.
async fn named(id: u32) -> String {
    format!("user-{id}")
}

#[lithia::test]
async fn a_body_that_awaits_is_pending_until_it_resolves() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let id: SourceHandle<u32> = node!(7);
    let name: DerivedHandle<String> = node!(|id| {
        gate.notified().await;
        format!("user-{}", id.get())
    });
    let child: DerivedHandle<usize> = node!(|name| name.get().len());
    lithia::flush().await;
    assert!(name.node.state().get() == State::Pending);
    assert_eq!((name.get().as_str(), *child.get()), ("", 0), "the child ran on the prior value");
    gate.notify_one();
    lithia::testing::settled(&name).await;
    assert!(name.node.state().get() == State::Ready);
    assert_eq!((name.get().as_str(), *child.get()), ("user-7", 6));
}

#[lithia::test]
async fn a_body_whose_value_is_a_future_awaits_it() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let n: SourceHandle<u32> = node!(3);
    let later: DerivedHandle<u32> = node!(|n| after(gate.clone(), *n.get() * 2));
    let ready: DerivedHandle<String> = node!(|n| named(*n.get()));
    lithia::flush().await;
    assert!(later.node.state().get() == State::Pending);
    assert_eq!(*later.get(), 0, "it starts with its type's default");
    gate.notify_one();
    lithia::testing::settled(&later).await;
    assert_eq!((*later.get(), ready.get().as_str()), (6, "user-3"));
    assert!(later.node.state().get() == State::Ready);
}

#[lithia::test]
async fn a_body_that_is_an_async_block_is_an_async_body() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let n: SourceHandle<u32> = node!(4);
    let block: DerivedHandle<u32> = node!(|n| async move {
        gate.notified().await;
        *n.get() + 1
    }, { init: 1 });
    lithia::flush().await;
    assert!(block.node.state().get() == State::Pending);
    assert_eq!(*block.get(), 1, "it starts with `init`");
    gate.notify_one();
    lithia::testing::settled(&block).await;
    assert_eq!(*block.get(), 5);
}

#[lithia::test]
async fn a_body_whose_value_is_a_future_starts_with_init() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let n: SourceHandle<u32> = node!(1);
    let later: DerivedHandle<u32> = node!(|n| after(gate.clone(), *n.get()), { init: 40 });
    let child: DerivedHandle<u32> = node!(|later| *later.get() + 2);
    lithia::flush().await;
    assert_eq!((*later.get(), *child.get()), (40, 42), "pending with `init`, its child ran on it");
    gate.notify_one();
    lithia::testing::settled(&later).await;
    assert_eq!((*later.get(), *child.get()), (1, 3));
}

#[lithia::test]
async fn new_input_supersedes_a_body_whose_value_is_a_future() {
    let input: SourceHandle<u32> = node!(0);
    let completed: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let slow: DerivedHandle<u32> = node!(|input| {
        let value: u32 = *input.get();
        let completed: Arc<AtomicU32> = completed.clone();
        async move {
            tokio::task::yield_now().await;
            tokio::task::yield_now().await;
            completed.fetch_add(1, Ordering::SeqCst);
            value * 2
        }
    });
    for value in 1..=20u32 {
        input.set(value);
        lithia::flush().await;
    }
    lithia::testing::settled(&input).await;
    assert_eq!(*slow.get(), 40);
    assert!(completed.load(Ordering::SeqCst) < 21, "superseded runs were aborted");
}

#[lithia::test]
async fn a_reader_of_its_state_sees_pending_while_its_future_waits() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let n: SourceHandle<u32> = node!(1);
    let later: DerivedHandle<u32> = node!(|n| after(gate.clone(), *n.get()));
    let seen: SourceHandle<Vec<State>> = node!(Vec::new());
    let _watch: DerivedHandle<()> = node!(|later.node.state() as state| {
        let now: State = *state.get();
        seen.update(|old: &Vec<State>| [old.as_slice(), &[now]].concat());
    });
    lithia_test::until(|| seen.get().contains(&State::Pending)).await;
    gate.notify_one();
    lithia_test::until(|| seen.get().last() == Some(&State::Ready)).await;
    assert_eq!(*later.get(), 1);
}

#[lithia::test]
async fn a_host_node_whose_value_is_a_future_emits_its_outputs_and_awaits_its_value() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let n: SourceHandle<u32> = node!(27);
    let split = node!(|n| (low: u32) {
        emit { low: *n.get() % 10 };
        after(gate.clone(), *n.get() / 10)
    });
    let host: &DerivedHandle<u32> = split.node.handle();
    lithia::flush().await;
    // The emit is the run's first item, as in an async body: the output has its value, the host-node not yet.
    assert_eq!((*split.node.get(), *split.low.get()), (0, 7));
    gate.notify_one();
    lithia::testing::settled(host).await;
    assert_eq!((*split.node.get(), *split.low.get()), (2, 7));
    assert!(split.low.node.state().get() == State::Ready);
}

#[lithia::test]
async fn a_body_in_parentheses_keeps_its_future_as_the_value() {
    let n: SourceHandle<u32> = node!(5);
    let kept: DerivedHandle<std::future::Ready<u32>> =
        node!(|n| (std::future::ready(*n.get())), { init: std::future::ready(0) });
    lithia::flush().await;
    assert!(kept.node.state().get() == State::Ready);
    let value: u32 = (*kept.get()).clone().await;
    assert_eq!(value, 5);
}

#[lithia::test]
async fn an_output_of_a_body_whose_value_is_a_future_is_ready_once_emitted_even_its_init() {
    let n: SourceHandle<u32> = node!(0);
    let split = node!(|n| (low) {
        emit { low: *n.get() % 10 };
        std::future::ready(*n.get() / 10)
    });
    lithia::testing::settled(split.node.handle()).await;
    assert!(split.node.state().get() == State::Ready);
    assert!(split.low.node.state().get() == State::Ready, "emitted its init, which is a value like any other");
    n.set(13);
    lithia::testing::settled(split.node.handle()).await;
    assert!(split.low.node.state().get() == State::Ready);
    assert_eq!((*split.node.get(), *split.low.get()), (1, 3));
}

/// The first value an output is given lands though it equals its `init`, whichever way the body emits it (spec §3.7 rule
/// 5). One thread, so no body runs before the streams of changes are there.
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn the_first_emit_of_an_output_is_a_change_whatever_it_equals() {
    let n: SourceHandle<u32> = node!(0);
    let plain = node!(|n| (low) { emit { low: *n.get() % 10 }; });
    let awaiting = node!(|n| (low) {
        emit { low: *n.get() % 10 };
        std::future::ready(*n.get() / 10)
    });
    let on_a_path = node!(|n| (low) {
        if *n.get() == 0 {
            emit { low: *n.get() % 10 };
        }
    });
    let mut streams: [(&str, Changes<u32>); 3] = [
        ("on every path", plain.low.changes()),
        ("beside an await", awaiting.low.changes()),
        ("on one path", on_a_path.low.changes()),
    ];
    for (case, changes) in &mut streams {
        assert_eq!(*changes.next().await.unwrap(), 0, "{case}");
    }
    for (case, changes) in &mut streams {
        let first: Option<Ref<u32>> =
            tokio::time::timeout(Duration::from_secs(5), changes.next()).await.expect("the first emit is a change");
        assert_eq!(*first.unwrap(), 0, "{case}");
    }
    n.set(100);
    lithia::testing::settled(plain.node.handle()).await;
    let [(_, plain), ..] = &mut streams;
    let none: bool =
        std::future::poll_fn(|cx: &mut Context<'_>| Poll::Ready(pin!(plain.next()).poll(cx).is_pending())).await;
    assert!(none, "a later emit of the value there is none");
}

#[lithia::test]
async fn a_typed_field_gives_its_type_to_an_open_body_and_awaits_a_future_of_it() {
    let base: SourceHandle<Vec<u32>> = node!(vec![1, 2]);
    let made = node!(
        doubled: Vec<u32> = |base| base.get().iter().map(|x: &u32| x * 2).collect(),
        first: u32 = |base| std::future::ready(base.get()[0]),
    );
    lithia::flush().await;
    lithia::testing::settled(&made.first).await;
    assert_eq!((made.doubled.get().as_slice(), *made.first.get()), (&[2, 4][..], 1));
}
