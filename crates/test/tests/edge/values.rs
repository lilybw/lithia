// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Writes, equality, closures and state transitions (spec §5.3, §6).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use lithia::{Changes, DerivedHandle, DisposedError, Failure, Ref, SetError, SourceHandle, State, node};

#[lithia::test]
async fn writes_are_visible_immediately() {
    let n: SourceHandle<u32> = node!(1);
    n.update(|v: &u32| v + 1);
    assert_eq!(*n.get(), 2);
    n.set(7);
    assert_eq!(*n.get(), 7);
    let list: SourceHandle<Vec<u32>> = node!(vec![1]);
    list.modify(|v: &mut Vec<u32>| v.push(2));
    assert_eq!(*list.get(), vec![1, 2]);
}

#[lithia::test]
async fn a_value_a_reader_holds_is_never_replaced_in_place() {
    // A value of up to 1 KiB that drops inline is replaced inside its `Arc` only while no reader holds it.
    let n: SourceHandle<[u64; 64]> = node!([1; 64]);
    let held: Ref<[u64; 64]> = n.get();
    n.set([2; 64]);
    assert_eq!(*held, [1; 64]);
    drop(held);
    n.modify(|v: &mut [u64; 64]| v[0] = 3);
    let held: Ref<[u64; 64]> = n.get();
    n.update(|v: &[u64; 64]| -> [u64; 64] { [v[0] + 1; 64] });
    assert_eq!((held[0], held[1]), (3, 2));
    assert_eq!(*n.get(), [4; 64]);
}

#[lithia::test]
async fn writes_inside_closures_panic_and_leave_values_unchanged() {
    let a: SourceHandle<u32> = node!(0);
    let b: SourceHandle<u32> = node!(0);
    let nested_write: std::thread::Result<()> = catch_unwind(AssertUnwindSafe(|| {
        a.update(|v: &u32| {
            b.set(1);
            *v + 1
        })
    }));
    assert!(nested_write.is_err());
    assert_eq!((*a.get(), *b.get()), (0, 0));

    let nested_reflow: std::thread::Result<()> = catch_unwind(AssertUnwindSafe(|| {
        a.update(|v: &u32| {
            lithia::reflow(&b);
            *v
        })
    }));
    assert!(nested_reflow.is_err());

    let nested_dispose: std::thread::Result<()> = catch_unwind(AssertUnwindSafe(|| {
        a.modify(|_v: &mut u32| lithia::dispose(&b));
    }));
    assert!(nested_dispose.is_err());
    assert!(b.node.state().get() == State::Ready);

    a.set(5); // the write lock does not poison
    assert_eq!(*a.get(), 5);
}

#[lithia::test]
async fn writes_inside_equals_panic() {
    let other: SourceHandle<u32> = node!(0);
    let probe: SourceHandle<u32> = other.clone();
    let n: SourceHandle<u32> = node!(
        0,
        {
            equals: move |_old: &u32, _new: &u32| {
                probe.set(9);
                false
            },
        },
    );
    let outcome: std::thread::Result<()> = catch_unwind(AssertUnwindSafe(|| n.set(1)));
    assert!(outcome.is_err());
    assert_eq!((*n.get(), *other.get()), (0, 0));
}

#[lithia::test]
async fn a_panicking_comparator_fails_the_write_and_keeps_the_value() {
    let n: SourceHandle<u32> = node!(
        1,
        {
            equals: |_old: &u32, new: &u32| {
                if *new == 13 {
                    panic!("unlucky");
                }
                false
            },
        },
    );
    let outcome: std::thread::Result<()> = catch_unwind(AssertUnwindSafe(|| n.set(13)));
    assert!(outcome.is_err());
    assert_eq!(*n.get(), 1);
    n.set(2);
    assert_eq!(*n.get(), 2);
}

#[lithia::test]
async fn a_panicking_comparator_fails_the_run() {
    let n: SourceHandle<u32> = node!(1);
    let picky: DerivedHandle<u32> = node!(
        |n| *n.get(),
        {
            equals: |_old: &u32, new: &u32| {
                if *new == 13 {
                    panic!("unlucky");
                }
                false
            },
        },
    );
    lithia::flush().await;
    assert_eq!(*picky.get(), 1);
    n.set(13);
    lithia::flush().await;
    assert!(picky.node.state().get() == State::Failed);
    assert_eq!(*picky.get(), 1);
    n.set(3);
    lithia::flush().await;
    assert!(picky.node.state().get() == State::Ready);
    assert_eq!(*picky.get(), 3);
}

#[lithia::test]
async fn nodes_created_inside_update_closures_are_delivered() {
    let n: SourceHandle<u32> = node!(2);
    let holder: SourceHandle<Option<DerivedHandle<u32>>> = node!(None);
    let source: SourceHandle<u32> = n.clone();
    holder.update(move |_old: &Option<DerivedHandle<u32>>| Some(node!(|source| *source.get() * 10)));
    lithia::flush().await;
    let child: DerivedHandle<u32> = (*holder.get()).clone().expect("created in the closure");
    assert_eq!(*child.get(), 20);
    n.set(3);
    lithia::flush().await;
    assert_eq!(*child.get(), 30);
}

#[lithia::test]
async fn nodes_created_inside_update_closures_outside_lithia_tasks_are_delivered() {
    let n: SourceHandle<u32> = node!(2);
    let holder: SourceHandle<Option<DerivedHandle<u32>>> = node!(None);
    let (source, slot): (SourceHandle<u32>, SourceHandle<Option<DerivedHandle<u32>>>) = (n.clone(), holder.clone());
    let runtime: tokio::runtime::Handle = tokio::runtime::Handle::current();
    // A thread of its own runs no lithia task: its closure's creation is delivered once the lock is released.
    std::thread::spawn(move || {
        let _entered: tokio::runtime::EnterGuard<'_> = runtime.enter();
        slot.update(move |_old: &Option<DerivedHandle<u32>>| Some(node!(|source| *source.get() * 10)));
    })
    .join()
    .unwrap();
    let child: DerivedHandle<u32> = (*holder.get()).clone().expect("created in the closure");
    let ran: Result<(), tokio::time::error::Elapsed> =
        tokio::time::timeout(Duration::from_secs(2), lithia_test::until(|| *child.get() == 20)).await;
    assert!(ran.is_ok(), "the node's first run was delivered: {}", *child.get());
}

/// How many times a watcher of `n` runs after `n` is set to the value it already holds.
async fn reruns_on_an_equal_write<K: lithia::NodeValue + Clone>(n: &SourceHandle<K>) -> u32 {
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let _watcher: DerivedHandle<()> = node!(|n| {
        let _ = n.get();
        runs.fetch_add(1, Ordering::SeqCst);
    });
    lithia::flush().await;
    n.set((*n.get()).clone());
    lithia::flush().await;
    runs.load(Ordering::SeqCst) - 1
}

/// Created where only `Clone` is known of `T`: no comparator.
fn created_without_eq<T: lithia::NodeValue + Clone>(value: T) -> SourceHandle<T> {
    node!(value)
}

/// Created where `T: PartialEq` is known: compared by `PartialEq`.
fn created_with_eq<T: lithia::NodeValue + PartialEq>(value: T) -> SourceHandle<T> {
    node!(value)
}

#[lithia::test]
async fn equal_values_change_nothing_by_default() {
    let source: SourceHandle<u32> = node!(1);
    assert_eq!(reruns_on_an_equal_write(&source).await, 0);
    let parity: DerivedHandle<bool> = node!(|source| *source.get() % 2 == 0);
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let _watcher: DerivedHandle<()> = node!(|parity| {
        let _ = parity.get();
        runs.fetch_add(1, Ordering::SeqCst);
    });
    lithia::flush().await;
    source.set(3); // a change, whose parity is equal: the watcher stays
    lithia::flush().await;
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    source.set(4);
    lithia::flush().await;
    assert_eq!(runs.load(Ordering::SeqCst), 2);
}

#[lithia::test]
async fn units_no_equals_and_generic_code_propagate_every_value() {
    let tick: SourceHandle<u32> = node!(0);
    let effect: DerivedHandle<()> = node!(|tick| {
        let _ = tick.get();
    });
    let after: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let _child: DerivedHandle<()> = node!(|effect| {
        let _ = effect.get();
        after.fetch_add(1, Ordering::SeqCst);
    });
    lithia::flush().await;
    tick.set(1);
    lithia::flush().await;
    assert_eq!(after.load(Ordering::SeqCst), 2, "each run of an effect is a change");
    assert_eq!(reruns_on_an_equal_write(&node!(1u32, { no_equals })).await, 1);
    assert_eq!(reruns_on_an_equal_write(&node!((), { no_equals })).await, 1);
    assert_eq!(reruns_on_an_equal_write(&node!(())).await, 1, "`()` is never compared");
    assert_eq!(reruns_on_an_equal_write(&created_without_eq(1u32)).await, 1);
    assert_eq!(reruns_on_an_equal_write(&created_with_eq(1u32)).await, 0);
    let never: SourceHandle<u32> = node!(1, { equals: |_: &u32, _: &u32| false });
    assert_eq!(reruns_on_an_equal_write(&never).await, 1, "`equals` replaces the default");
}

#[lithia::test]
async fn a_rejected_write_hands_its_value_back() {
    // The value is moved into the write, so only `SetError` can return it.
    let n: SourceHandle<Vec<String>> = node!(Vec::new());
    lithia::dispose(&n);
    let order: Vec<String> = vec!["first".to_string()];
    let Err(SetError(back)) = n.try_set(order) else { panic!("a write to a ghost is rejected") };
    assert_eq!(back, ["first"]);
    assert_eq!(SetError(1u8).to_string(), "the node was disposed or has ended, so the value was not written");
}

#[lithia::test]
async fn try_operations_report_ghosts() {
    let n: SourceHandle<u32> = node!(1);
    lithia::dispose(&n);
    assert_eq!(n.try_get(), Err(DisposedError));
    assert_eq!(n.try_get().unwrap_err().to_string(), "the node was disposed or has ended");
    assert_eq!(n.try_set(2), Err(SetError(2)));
    assert_eq!(DisposedError::from(SetError(2)), DisposedError); // `?` turns a rejected write into `DisposedError`
    assert_eq!(n.try_update(|v: &u32| v + 1), Err(DisposedError));
    assert_eq!(n.try_modify(|v: &mut u32| *v += 1), Err(DisposedError));
    assert_eq!(lithia::try_reflow(&n), Err(DisposedError));
    let read: std::thread::Result<Ref<u32>> = catch_unwind(AssertUnwindSafe(|| n.get()));
    let message: String = match read {
        Ok(_) => panic!("reading a ghost under `disposed: FAIL` must panic"),
        Err(payload) => payload.downcast_ref::<String>().cloned().unwrap_or_default(),
    };
    assert!(message.contains("values.rs"), "the panic names the site: {message}");
    assert!(catch_unwind(AssertUnwindSafe(|| n.set(3))).is_err());
    assert!(catch_unwind(AssertUnwindSafe(|| lithia::reflow(&n))).is_err());
}

#[lithia::test]
async fn equal_writes_do_not_reach_changes() {
    let n: SourceHandle<u32> = node!(1, { equals: lithia::eq });
    let mut stream: Changes<u32> = n.changes();
    assert_eq!(format!("{stream:?}"), "Changes { ended: false }");
    assert_eq!(*stream.next().await.unwrap(), 1);
    n.set(1);
    let next: Result<Option<Ref<u32>>, tokio::time::error::Elapsed> =
        tokio::time::timeout(Duration::from_millis(30), stream.next()).await;
    assert!(next.is_err(), "an equal write is skipped");
    n.set(2);
    assert_eq!(*stream.next().await.unwrap(), 2);
}

#[lithia::test]
async fn an_option_value_may_be_any_expression_of_its_type() {
    let mask: lithia::disposed::Disposed = lithia::disposed::MASK;
    let literal: SourceHandle<u32> = node!(1, { disposed: MASK });
    let computed: SourceHandle<u32> = node!(2, { disposed: mask });
    lithia::dispose(&literal);
    lithia::dispose(&computed);
    assert_eq!((*literal.get(), *computed.get()), (1, 2));
    assert_eq!(format!("{mask:?} {:?}", lithia::resilience::NONE), "disposed::MASK resilience::NONE");
}

#[lithia::test]
async fn reflow_of_a_derived_node_reruns_it_and_its_children() {
    let a: SourceHandle<i32> = node!(1);
    let body_runs: SourceHandle<u32> = node!(0);
    let child_runs: SourceHandle<u32> = node!(0);
    let same: DerivedHandle<i32> = node!(
        |a| {
            body_runs.update(|n: &u32| n + 1);
            *a.get()
        },
        { equals: lithia::eq },
    );
    let _child: DerivedHandle<()> = node!(|same| child_runs.update(|n: &u32| n + 1));
    lithia::flush().await;
    assert_eq!((*body_runs.get(), *child_runs.get()), (1, 1));
    lithia::reflow(&same);
    lithia::flush().await;
    assert_eq!((*body_runs.get(), *child_runs.get()), (2, 2));
}

#[lithia::test]
async fn state_follows_runs_failures_and_writes() {
    let n: SourceHandle<u32> = node!(1);
    let derived: DerivedHandle<u32> = node!(|n| *n.get());
    assert!(derived.node.state().get() == State::Pending);
    assert!(n.node.state().get() == State::Ready);
    lithia::flush().await;
    assert!(derived.node.state().get() == State::Ready);

    let broken: SourceHandle<u32> = node!(async {
        tokio::time::sleep(Duration::from_millis(5)).await;
        panic!("async source failed")
    });
    lithia::testing::settled(&broken).await;
    assert_eq!(broken.node.state().get(), State::Failed);
    match &*broken.node.error().get() {
        Some(failure) => assert_eq!(failure.message, "async source failed"),
        None => panic!("a failed node holds its failure"),
    }
    broken.set(4); // a write is a new run, which clears the failure
    assert_eq!(*broken.get(), 4);
    // Its state is the stabilized one, which its delivery stabilizes.
    assert!(broken.node.state().get() == State::Failed);
    lithia::flush().await;
    assert!(broken.node.state().get() == State::Ready);
}

#[lithia::test]
async fn a_rerun_in_flight_is_pending_and_clears_a_failure_as_it_starts() {
    let n: SourceHandle<u32> = node!(0);
    let gate: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let slow: DerivedHandle<u32> = node!(async |n| {
        let value: u32 = *n.get();
        assert_ne!(value, 1, "the body refuses 1");
        if value > 1 {
            gate.notified().await;
        }
        value
    });
    lithia::flush().await;
    assert!(slow.node.state().get() == State::Ready);
    n.set(1);
    lithia::flush().await;
    assert!(slow.node.state().get() == State::Failed);
    n.set(2); // the rerun starts, and waits at the gate: no longer failed, not yet ready
    lithia::flush().await;
    assert_eq!(slow.node.state().get(), State::Pending);
    gate.notify_one();
    lithia::testing::settled(&slow).await;
    assert!(slow.node.state().get() == State::Ready);
    assert_eq!(*slow.get(), 2);
}

#[lithia::test]
async fn a_node_failing_through_its_parent_again_stays_failed() {
    let n: SourceHandle<u32> = node!(0);
    let parent: DerivedHandle<u32> = node!(|n| {
        let value: u32 = *n.get();
        assert!(value == 0, "the parent refuses {value}");
        value
    });
    let child: DerivedHandle<u32> = node!(|parent| *parent.get(), { resilience: NONE });
    lithia::flush().await;
    for value in 1..=3 {
        n.set(value); // the parent fails again; the child fails through it again
        lithia::flush().await;
        assert_eq!(child.node.state().get(), State::Failed, "{value}");
    }
}

#[lithia::test]
async fn a_node_failed_by_a_parent_that_stays_failed_keeps_its_failure() {
    let n: SourceHandle<u32> = node!(1);
    let q: SourceHandle<u32> = node!(0);
    let failing: DerivedHandle<u32> = node!(|n| {
        let value: u32 = *n.get();
        assert!(value == 0, "the parent refuses {value}");
        value
    });
    let strict: DerivedHandle<u32> = node!(|failing, q| *failing.get() + *q.get(), { resilience: NONE });
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let reader: DerivedHandle<bool> = node!(|strict.node.error() as error| {
        runs.fetch_add(1, Ordering::SeqCst);
        error.get().is_some()
    });
    lithia::flush().await;
    assert!(*reader.get(), "failed through its parent");
    let failure: Option<Arc<Failure>> = (*strict.node.error().get()).clone();
    let ran: u32 = runs.load(Ordering::SeqCst);
    for value in 1..=3 {
        q.set(value); // reaches the child, whose parent still fails with the same failure
        lithia::flush().await;
        assert_eq!(strict.node.state().get(), State::Failed, "{value}");
    }
    let kept: Option<Arc<Failure>> = (*strict.node.error().get()).clone();
    assert!(
        matches!((&failure, &kept), (Some(was), Some(is)) if Arc::ptr_eq(was, is)),
        "a failure that holds again is kept"
    );
    assert_eq!(runs.load(Ordering::SeqCst), ran, "the error's reader reran for the same failure");
    drop((n, reader));
}

#[lithia::test]
async fn a_node_failed_by_a_disposed_parent_keeps_its_failure() {
    let q: SourceHandle<u32> = node!(0);
    let doomed: SourceHandle<u32> = node!(1);
    let strict: DerivedHandle<u32> = node!(|doomed, q| *q.get(), { resilience: NONE });
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let reader: DerivedHandle<bool> = node!(|strict.node.error() as error| {
        runs.fetch_add(1, Ordering::SeqCst);
        error.get().is_some()
    });
    lithia::flush().await;
    lithia::dispose(&doomed);
    lithia::flush().await;
    assert!(*reader.get(), "failed through its disposed parent");
    let failure: Option<Arc<Failure>> = (*strict.node.error().get()).clone();
    let ran: u32 = runs.load(Ordering::SeqCst);
    for value in 1..=3 {
        q.set(value);
        lithia::flush().await;
    }
    let kept: Option<Arc<Failure>> = (*strict.node.error().get()).clone();
    assert!(
        matches!((&failure, &kept), (Some(was), Some(is)) if Arc::ptr_eq(was, is)),
        "a failure that holds again is kept"
    );
    assert_eq!(runs.load(Ordering::SeqCst), ran, "the error's reader reran for the same failure");
    drop(reader);
}

#[lithia::test]
async fn a_write_before_the_first_item_keeps_the_block_from_running() {
    let ran: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
    let flag: Arc<AtomicBool> = ran.clone();
    let slow: SourceHandle<u32> = node!(async move {
        flag.store(true, Ordering::SeqCst);
        1
    });
    slow.set(2);
    lithia::testing::settled(&slow).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!ran.load(Ordering::SeqCst), "a superseded block never starts");
    assert_eq!(*slow.get(), 2);
}

#[lithia::test]
async fn a_non_resilient_child_whose_parent_recovers_unchanged_is_restored_without_running() {
    let n: SourceHandle<i32> = node!(1);
    let inv: DerivedHandle<i32> = node!(|n| 100 / *n.get(), { equals: lithia::eq });
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let strict: DerivedHandle<i32> = node!(
        |inv| {
            runs.fetch_add(1, Ordering::SeqCst);
            *inv.get() + 1
        },
        { resilience: NONE },
    );
    lithia::flush().await;
    n.set(0); // `inv` fails, and `strict` with it, without running
    lithia::flush().await;
    assert!(strict.node.state().get() == State::Failed);
    n.set(1); // `inv` recovers to an equal value: only its state changed
    lithia::flush().await;
    assert!(strict.node.state().get() == State::Ready);
    assert_eq!((*strict.get(), runs.load(Ordering::SeqCst)), (101, 1));
    n.set(2); // a real change runs it
    lithia::flush().await;
    assert_eq!((*strict.get(), runs.load(Ordering::SeqCst)), (51, 2));
}

#[lithia::test]
async fn with_reads_the_value_in_place_and_refuses_writes() {
    let name: SourceHandle<String> = node!("ada".to_string());
    let other: SourceHandle<u32> = node!(0);
    assert_eq!(name.with(|name: &String| name.to_uppercase()), "ADA");
    // A read of the same node inside `with` does not wait on its own lock.
    assert_eq!(name.with(|outer: &String| name.with(|inner: &String| outer.len() + inner.len())), 6);
    let written: std::thread::Result<()> =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| name.with(|_: &String| other.set(1))));
    assert!(written.is_err(), "a write inside `with` must panic");
    assert_eq!(*other.get(), 0);
}

#[lithia::test]
async fn a_held_ref_keeps_its_value_while_the_node_moves_on() {
    // A value is replaced inside its allocation only while nothing holds it (spec §3.3, §10.3).
    let source: SourceHandle<u64> = node!(1);
    let double: DerivedHandle<u64> = node!(|source| *source.get() * 2);
    let text: DerivedHandle<String> = node!(|source| source.get().to_string());
    lithia::flush().await;
    let (held, held_text, held_source): (Ref<u64>, Ref<String>, Ref<u64>) = (double.get(), text.get(), source.get());
    source.set(2);
    lithia::flush().await;
    assert_eq!((*held, held_text.as_str(), *held_source), (2, "1", 1));
    assert_eq!((*double.get(), text.get().as_str(), *source.get()), (4, "2", 2));
    assert!(!Ref::ptr_eq(&held, &double.get()));
    drop((held, held_text, held_source));
    for round in 3..6 {
        source.update(|v: &u64| v + 1);
        lithia::flush().await;
        assert_eq!((*double.get(), text.get().as_str(), *source.get()), (round * 2, round.to_string().as_str(), round));
    }
    let again: Ref<u64> = double.get();
    source.set(9);
    lithia::flush().await;
    assert_eq!((*again, *double.get()), (10, 18));
}
