// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Sub-nodes: a child reads some of a parent's sub-nodes and reruns only when one of them changes (spec §7.6).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use lithia::{DerivedHandle, SourceHandle, node};

lithia::__lita_access!("15fc9ad9");
use lithia_access::{Options, SubNode, SubNodeSet};

const FIRST: SubNode = SubNode::part(0);
const SECOND: SubNode = SubNode::part(1);

/// Two sub-nodes of a pair: `FIRST` for `.0`, `SECOND` for `.1`.
fn pair_diff(old: &(u32, u32), new: &(u32, u32)) -> SubNodeSet {
    let first: SubNodeSet = if old.0 != new.0 { FIRST.into() } else { SubNodeSet::EMPTY };
    if old.1 != new.1 { first.with(SECOND) } else { first }
}

fn two_sub_nodes(options: Options<(u32, u32)>) -> Options<(u32, u32)> {
    lithia_access::sub_nodes(options, 2, pair_diff)
}

fn first_sub_node<K>(options: Options<K>) -> Options<K> {
    lithia_access::reads(options, &[&[FIRST]])
}

fn second_sub_node<K>(options: Options<K>) -> Options<K> {
    lithia_access::reads(options, &[&[SECOND]])
}

fn count(runs: &AtomicU32) -> u32 {
    runs.load(Ordering::SeqCst)
}

#[lithia::test]
async fn a_child_of_one_sub_node_reruns_only_when_that_sub_node_changes() {
    let pair: SourceHandle<(u32, u32)> = node!((0, 0), { __layer: two_sub_nodes });
    let (a, b, both): (Arc<AtomicU32>, Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
    let first: DerivedHandle<u32> = node!(
        |pair| {
            a.fetch_add(1, Ordering::SeqCst);
            pair.get().0
        },
        { __layer: first_sub_node },
    );
    let second: DerivedHandle<u32> = node!(
        |pair| {
            b.fetch_add(1, Ordering::SeqCst);
            pair.get().1
        },
        { __layer: second_sub_node },
    );
    let sum: DerivedHandle<u32> = node!(|pair| {
        both.fetch_add(1, Ordering::SeqCst);
        pair.get().0 + pair.get().1
    });
    lithia::flush().await;
    assert_eq!((count(&a), count(&b), count(&both)), (1, 1, 1), "first runs");
    pair.set((0, 7));
    lithia::flush().await;
    assert_eq!((*first.get(), *second.get(), *sum.get()), (0, 7, 7));
    assert_eq!((count(&a), count(&b), count(&both)), (1, 2, 2), "only the second sub-node changed");
    pair.set((3, 7));
    lithia::flush().await;
    assert_eq!((count(&a), count(&b), count(&both)), (2, 2, 3), "only the first sub-node changed");
    pair.set((3, 7));
    lithia::flush().await;
    assert_eq!((count(&a), count(&b), count(&both)), (2, 2, 3), "no sub-node changed");
}

/// A derived node's releases reach every child, so each child of it filters by the sub-nodes it reads
/// (spec §7.6, Filtered releases).
#[lithia::test]
async fn a_child_of_a_derived_node_with_sub_nodes_reruns_only_when_its_sub_node_changes() {
    let input: SourceHandle<(u32, u32)> = node!((0, 0));
    let pair: DerivedHandle<(u32, u32)> = node!(|input| *input.get(), { __layer: two_sub_nodes });
    let (a, b): (Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
    let first: DerivedHandle<u32> = node!(
        |pair| {
            a.fetch_add(1, Ordering::SeqCst);
            pair.get().0
        },
        { __layer: first_sub_node },
    );
    let second: DerivedHandle<u32> = node!(
        |pair| {
            b.fetch_add(1, Ordering::SeqCst);
            pair.get().1
        },
        { __layer: second_sub_node },
    );
    lithia::flush().await;
    assert_eq!((count(&a), count(&b)), (1, 1), "first runs");
    input.set((0, 7));
    lithia::flush().await;
    assert_eq!((*first.get(), *second.get()), (0, 7));
    assert_eq!((count(&a), count(&b)), (1, 2), "only the second sub-node changed");
    input.set((3, 7));
    lithia::flush().await;
    assert_eq!((count(&a), count(&b)), (2, 2), "only the first sub-node changed");
}

#[lithia::test]
async fn sub_nodes_filter_framed_releases_below_a_join() {
    // A join below the pair makes its region framed, not solo (spec §7.2, Framing).
    let pair: SourceHandle<(u32, u32)> = node!((0, 0), { __layer: two_sub_nodes });
    let other: SourceHandle<u32> = node!(100);
    let (a, j): (Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
    let first: DerivedHandle<u32> = node!(
        |pair| {
            a.fetch_add(1, Ordering::SeqCst);
            pair.get().0
        },
        { __layer: first_sub_node },
    );
    let join: DerivedHandle<u32> = node!(|first, other| {
        j.fetch_add(1, Ordering::SeqCst);
        *first.get() + *other.get()
    });
    lithia::flush().await;
    pair.set((0, 5));
    lithia::flush().await;
    assert_eq!((count(&a), count(&j)), (1, 1), "the second sub-node's change stops at the first child");
    pair.set((4, 5));
    lithia::flush().await;
    assert_eq!((*join.get(), count(&a), count(&j)), (104, 2, 2));
}

#[lithia::test]
async fn a_derived_node_with_sub_nodes_releases_only_changed_sub_nodes() {
    let source: SourceHandle<u32> = node!(0);
    // Sub-node 0 is the value halved, sub-node 1 its parity: most writes change only one.
    let split: DerivedHandle<(u32, u32)> =
        node!(|source| (*source.get() / 2, *source.get() % 2), { __layer: two_sub_nodes });
    let (half, parity, join): (Arc<AtomicU32>, Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
    let h: DerivedHandle<u32> = node!(
        |split| {
            half.fetch_add(1, Ordering::SeqCst);
            split.get().0
        },
        { __layer: first_sub_node },
    );
    let p: DerivedHandle<u32> = node!(
        |split| {
            parity.fetch_add(1, Ordering::SeqCst);
            split.get().1
        },
        { __layer: second_sub_node },
    );
    // A diamond through both sub-nodes' readers joins consistent values.
    let both: DerivedHandle<u32> = node!(|h, p| {
        join.fetch_add(1, Ordering::SeqCst);
        *h.get() * 2 + *p.get()
    });
    lithia::flush().await;
    assert_eq!((count(&half), count(&parity), count(&join)), (1, 1, 1));
    source.set(1); // half 0 -> 0, parity 0 -> 1
    lithia::flush().await;
    assert_eq!((*both.get(), count(&half), count(&parity), count(&join)), (1, 1, 2, 2));
    source.set(3); // half 0 -> 1, parity 1 -> 1
    lithia::flush().await;
    assert_eq!((*both.get(), count(&half), count(&parity), count(&join)), (3, 2, 2, 3));
    source.set(2); // half 1 -> 1, parity 1 -> 0
    lithia::flush().await;
    assert_eq!((*both.get(), count(&half), count(&parity), count(&join)), (2, 2, 3, 4));
}

#[lithia::test]
async fn a_reflow_reruns_the_readers_of_every_sub_node() {
    let pair: SourceHandle<(u32, u32)> = node!((0, 0), { __layer: two_sub_nodes });
    let (a, b): (Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
    let _first: DerivedHandle<u32> = node!(
        |pair| {
            a.fetch_add(1, Ordering::SeqCst);
            pair.get().0
        },
        { __layer: first_sub_node },
    );
    let _second: DerivedHandle<u32> = node!(
        |pair| {
            b.fetch_add(1, Ordering::SeqCst);
            pair.get().1
        },
        { __layer: second_sub_node },
    );
    lithia::flush().await;
    lithia::reflow(&pair);
    lithia::flush().await;
    assert_eq!((count(&a), count(&b)), (2, 2));
}

#[lithia::test]
async fn a_recovered_child_ignores_changes_to_sub_nodes_it_does_not_read() {
    let n: SourceHandle<i32> = node!(1);
    let inv: DerivedHandle<i32> = node!(|n| 100 / *n.get(), { equals: lithia::eq });
    let pair: SourceHandle<(u32, u32)> = node!((0, 0), { __layer: two_sub_nodes });
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let strict: DerivedHandle<i32> = node!(
        |inv, pair| {
            runs.fetch_add(1, Ordering::SeqCst);
            *inv.get() + pair.get().0 as i32
        },
        { resilience: NONE, __layer: |o: Options<i32>| lithia_access::reads(o, &[&[SubNode::NODE], &[FIRST]]) },
    );
    lithia::flush().await;
    n.set(0); // `inv` fails, and `strict` with it
    lithia::flush().await;
    pair.set((0, 9)); // a sub-node `strict` does not read
    lithia::flush().await;
    n.set(1); // `inv` recovers to an equal value (spec §9.2)
    lithia::flush().await;
    assert!(strict.node.state().get() == lithia::State::Ready);
    assert_eq!((*strict.get(), count(&runs)), (100, 1), "restored without running");
}

/// A gate a body blocks on until the test opens it.
type Gate = Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>;

fn wait(gate: &Gate) {
    let (open, opened): &(std::sync::Mutex<bool>, std::sync::Condvar) = gate;
    let mut guard: std::sync::MutexGuard<'_, bool> = open.lock().unwrap();
    while !*guard {
        guard = opened.wait(guard).unwrap();
    }
}

fn open(gate: &Gate) {
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_write_to_one_sub_node_does_not_wait_for_a_reader_of_another() {
    let pair: SourceHandle<(u32, u32)> = node!((0, 0), { __layer: two_sub_nodes });
    let started: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
    let gate: Gate = Default::default();
    // A reader of the second sub-node whose run blocks on the test once that sub-node is set.
    let slow: DerivedHandle<u32> = node!(
        |pair| {
            let value: u32 = pair.get().1;
            if value > 0 {
                started.store(true, Ordering::SeqCst);
                tokio::task::block_in_place(|| wait(gate));
            }
            value
        },
        { __layer: second_sub_node },
    );
    lithia::flush().await;
    pair.update(|(a, _): &(u32, u32)| (*a, 1));
    lithia_test::until(|| started.load(Ordering::SeqCst)).await;
    // Another scope writes the first sub-node: its flush owes nothing to the reader's run (spec §11.3).
    let other: SourceHandle<(u32, u32)> = pair.clone();
    let written: tokio::task::JoinHandle<()> = tokio::spawn(async move {
        other.update(|(_, b): &(u32, u32)| (5, *b));
        lithia::flush().await;
    });
    let flushed: bool = tokio::time::timeout(Duration::from_secs(5), written).await.is_ok();
    open(&gate);
    lithia::flush().await;
    assert!(flushed, "the first sub-node's write waited for the second sub-node's reader");
    assert_eq!((*pair.get(), *slow.get()), ((5, 1), 1));
}

/// As above, through a derived node with sub-nodes, whose releases reach every child: the reader of the
/// other sub-node settles its entry unchanged instead of joining its run (spec §7.6, Filtered releases).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_change_of_one_sub_node_of_a_derived_node_does_not_wait_for_a_reader_of_another() {
    let input: SourceHandle<(u32, u32)> = node!((0, 0));
    let pair: DerivedHandle<(u32, u32)> = node!(|input| *input.get(), { __layer: two_sub_nodes });
    let started: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
    let gate: Gate = Default::default();
    let slow: DerivedHandle<u32> = node!(
        |pair| {
            let value: u32 = pair.get().1;
            if value > 0 {
                started.store(true, Ordering::SeqCst);
                tokio::task::block_in_place(|| wait(gate));
            }
            value
        },
        { __layer: second_sub_node },
    );
    lithia::flush().await;
    input.update(|(a, _): &(u32, u32)| (*a, 1));
    lithia_test::until(|| started.load(Ordering::SeqCst)).await;
    let other: SourceHandle<(u32, u32)> = input.clone();
    let written: tokio::task::JoinHandle<()> = tokio::spawn(async move {
        other.update(|(_, b): &(u32, u32)| (5, *b));
        lithia::flush().await;
    });
    let flushed: bool = tokio::time::timeout(Duration::from_secs(5), written).await.is_ok();
    open(&gate);
    lithia::flush().await;
    assert!(flushed, "the first sub-node's change waited for the second sub-node's reader");
    assert_eq!((*pair.get(), *slow.get()), ((5, 1), 1));
}

/// The kind of a state, for comparing what a reader saw.
fn kind(state: lithia::State) -> u32 {
    match state {
        lithia::State::Ready => 0,
        lithia::State::Pending => 1,
        lithia::State::Failed => 2,
        _ => 3,
    }
}

fn state_stamp<K>(options: Options<K>) -> Options<K> {
    lithia_access::reads(options, &[&[SubNode::STATE]])
}

fn error_stamp<K>(options: Options<K>) -> Options<K> {
    lithia_access::reads(options, &[&[SubNode::ERROR]])
}

#[lithia::test]
async fn readers_of_the_state_and_error_stamps_run_when_either_changes() {
    let n: SourceHandle<i32> = node!(1);
    // Two sub-nodes: a quotient and the input's parity; it fails while the input is not positive.
    let cell: DerivedHandle<(u32, u32)> = node!(
        |n| {
            let input: i32 = *n.get();
            assert!(input > 0, "not positive");
            ((100 / input) as u32, (input % 2) as u32)
        },
        { __layer: two_sub_nodes },
    );
    let (state, error, value, plain): (Arc<AtomicU32>, Arc<AtomicU32>, Arc<AtomicU32>, Arc<AtomicU32>) =
        Default::default();
    let seen: DerivedHandle<u32> = node!(
        |cell| {
            state.fetch_add(1, Ordering::SeqCst);
            kind(*cell.node.state().get())
        },
        { __layer: state_stamp },
    );
    let _error: DerivedHandle<u32> = node!(
        |cell| {
            error.fetch_add(1, Ordering::SeqCst);
            kind(*cell.node.state().get())
        },
        { __layer: error_stamp },
    );
    let _value: DerivedHandle<u32> = node!(
        |cell| {
            value.fetch_add(1, Ordering::SeqCst);
            cell.get().1
        },
        { __layer: second_sub_node },
    );
    let _plain: DerivedHandle<u32> = node!(|cell| {
        plain.fetch_add(1, Ordering::SeqCst);
        cell.get().1
    });
    lithia::flush().await;
    let runs = || -> (u32, u32, u32, u32) { (count(&state), count(&error), count(&value), count(&plain)) };
    assert_eq!(runs(), (1, 1, 1, 1), "first runs");
    n.set(3); // the quotient changes, the parity does not, the state and error neither
    lithia::flush().await;
    assert_eq!(runs(), (1, 1, 1, 2));
    n.set(0); // fails: state and error change, values do not
    lithia::flush().await;
    assert_eq!((runs(), *seen.get()), ((2, 2, 1, 2), 2));
    n.set(-1); // fails again, anew: the error changes, the state does not
    lithia::flush().await;
    assert_eq!(runs(), (2, 3, 1, 2));
    n.set(4); // recovers with new values on both sub-nodes
    lithia::flush().await;
    assert_eq!((runs(), *seen.get()), ((3, 4, 2, 3), 0));
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_reader_of_the_state_sees_an_async_cell_pending_then_ready() {
    let n: SourceHandle<u32> = node!(0);
    let gate: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let cell: DerivedHandle<(u32, u32)> = node!(
        async |n| {
            let input: u32 = *n.get();
            if input > 0 {
                gate.notified().await;
            }
            (input, 0)
        },
        { init: (0, 0), __layer: two_sub_nodes },
    );
    let (runs, last): (Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
    let _seen: DerivedHandle<u32> = node!(
        |cell| {
            let seen: u32 = kind(*cell.node.state().get());
            last.store(seen, Ordering::SeqCst);
            runs.fetch_add(1, Ordering::SeqCst)
        },
        { __layer: state_stamp },
    );
    lithia::testing::settled(&cell).await;
    lithia::flush().await;
    let before: u32 = count(&runs);
    n.set(1); // the run suspends: the cell is pending, stabilized for its state's reader
    lithia_test::until(|| count(&runs) == before + 1).await;
    assert_eq!(last.load(Ordering::SeqCst), 1, "pending");
    gate.notify_one(); // the item: ready again
    lithia_test::until(|| count(&runs) == before + 2).await;
    assert_eq!((last.load(Ordering::SeqCst), *cell.get()), (0, (1, 0)), "ready");
    lithia::testing::settled(&cell).await;
    lithia::flush().await;
    assert_eq!(count(&runs), before + 2, "no more than the two changes");
}

#[lithia::test]
async fn a_sub_graph_and_its_setter_write_their_host_node_until_it_is_disposed() {
    use lithia::Writable;
    let rect = node!(w: 2u32, h: 3u32);
    let set = rect.setter();
    assert!(rect.try_set(()).is_ok() && set.try_set(()).is_ok());
    rect.set(());
    set.set(());
    lithia::dispose(&rect);
    assert!(rect.try_set(()).is_err() && set.try_set(()).is_err(), "a ghost refuses a write");
    let panics = |write: &dyn Fn()| std::panic::catch_unwind(std::panic::AssertUnwindSafe(write)).is_err();
    assert!(panics(&|| rect.set(())) && panics(&|| set.set(())), "and `set` panics on it");
}

/// The parts of a store of 64 fields in which two stores differ: one per field.
fn store_diff(old: &[u32; 64], new: &[u32; 64]) -> SubNodeSet {
    (0..64u8)
        .filter(|f: &u8| old[usize::from(*f)] != new[usize::from(*f)])
        .fold(SubNodeSet::EMPTY, |set: SubNodeSet, f: u8| set.with(SubNode::part(f)))
}

#[lithia::test]
async fn every_part_of_a_node_has_a_change_stamp_of_its_own_up_to_the_sixty_fourth() {
    let store: SourceHandle<[u32; 64]> =
        node!([0u32; 64], { __layer: |o: Options<[u32; 64]>| lithia_access::sub_nodes(o, 64, store_diff) });
    let (last, both): (Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
    let _last: DerivedHandle<u32> = node!(
        |store| {
            last.fetch_add(1, Ordering::SeqCst);
            store.get()[63]
        },
        { __layer: |o: Options<u32>| lithia_access::reads(o, &[&[SubNode::part(63)]]) },
    );
    // Two parts of one parent are two edges to it, and one run for a change of both.
    let _both: DerivedHandle<u32> = node!(
        |store| {
            both.fetch_add(1, Ordering::SeqCst);
            store.get()[62] + store.get()[63]
        },
        { __layer: |o: Options<u32>| lithia_access::reads(o, &[&[SubNode::part(62), SubNode::part(63)]]) },
    );
    lithia::flush().await;
    store.modify(|v: &mut [u32; 64]| v[62] = 1); // a stamp of its own: the reader of the last part does not run
    lithia::flush().await;
    assert_eq!((count(&last), count(&both)), (1, 2));
    store.modify(|v: &mut [u32; 64]| {
        v[62] = 2;
        v[63] = 2;
    });
    lithia::flush().await;
    assert_eq!((count(&last), count(&both)), (2, 3));
}

/// A host-node's own value has no parts, its outputs having the other change stamps: a part a diff names there is its
/// own value's change, and no output's (spec §7.6).
#[lithia::test]
async fn a_host_node_with_outputs_takes_a_write_that_changes_a_part_of_its_own_value() {
    let host = node!((a: u32) { emit { node: (0u32, 0u32), a: 1 } }, { __layer: two_sub_nodes });
    let (whole, output): (SourceHandle<(u32, u32)>, SourceHandle<u32>) = (host.node.handle().clone(), host.a.clone());
    let runs: Arc<AtomicU32> = Arc::default();
    let second: DerivedHandle<u32> = node!(|whole| whole.get().1);
    let _output: DerivedHandle<u32> = node!(|output| {
        runs.fetch_add(1, Ordering::SeqCst);
        *output.get()
    });
    lithia::flush().await;
    host.node.set((3, 0)); // the part numbered as the output is
    lithia::flush().await;
    host.node.set((3, 7)); // the part past the last output
    lithia::flush().await;
    assert_eq!((*second.get(), count(&runs)), (7, 1), "the output's reader ran for its first value alone");
}
