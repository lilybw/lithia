// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `key` on a node with outputs: what a refresh writes to them, and what makes a new node (spec §3.7, §4.7; §10.1,
//! Keyed nodes).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedHandle, Metadata, SourceHandle, State, node};
use lithia_test::until;
use tokio::sync::Notify;

fn count(counter: &AtomicU32) -> u32 {
    counter.load(Ordering::SeqCst)
}

/// `value` once `gate` lets it through.
async fn once(gate: Arc<Notify>, value: u32) -> u32 {
    gate.notified().await;
    value
}

/// Two sources a creator made with one keyed block.
type TwoSources = (SourceHandle<u32>, SourceHandle<u32>);

/// A source and a derived output, of two keyed nodes a creator made.
type SourceAndDerived = (SourceHandle<u32>, DerivedHandle<u32>);

/// The output a creator made in one of two types at one site.
type NumberOrText = (Option<SourceHandle<u32>>, Option<SourceHandle<String>>);

/// Two outputs a creator made with one keyed closure.
type TwoDerived = (DerivedHandle<u32>, DerivedHandle<u32>);

/// What the block emits is written to the node there is, an output it doesn't emit keeps its value, and a creation with
/// the same captures leaves both alone.
#[lithia::test]
async fn a_refreshed_source_writes_the_outputs_its_block_emits_and_keeps_the_others() {
    let picked: SourceHandle<u32> = node!(1);
    let rerun: SourceHandle<u32> = node!(0);
    let made: DerivedHandle<Option<TwoSources>> = node!(|picked, rerun| {
        let _ = rerun.get();
        let from: u32 = *picked.get();
        let pair = node!((low, double) {
            if from < 10 {
                emit { low: from };
            }
            emit { double: from * 2 };
        }, { key: 0u8 });
        Some((pair.low.clone(), pair.double.clone()))
    });
    lithia::flush().await;
    let (low, double): TwoSources = (*made.get()).clone().expect("made");
    assert_eq!((*low.get(), *double.get()), (1, 2));
    low.set(5);
    double.set(6);
    rerun.set(1);
    lithia::flush().await;
    assert_eq!((*low.get(), *double.get()), (5, 6), "the same captures write nothing");
    picked.set(20);
    lithia::flush().await;
    assert_eq!((*low.get(), *double.get()), (5, 40));
    low.set(8);
    assert_eq!(*made.get().as_ref().as_ref().expect("made").0.get(), 8, "one node throughout");
}

/// A derived node's body reruns with the new captures, its outputs the same ones.
#[lithia::test]
async fn a_refreshed_derived_node_reruns_and_feeds_the_same_outputs() {
    let input: SourceHandle<u32> = node!(34);
    let base: SourceHandle<u32> = node!(10);
    let rerun: SourceHandle<u32> = node!(0);
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let made: DerivedHandle<Option<TwoDerived>> = node!(|base, rerun| {
        let _ = rerun.get();
        let by: u32 = *base.get();
        let split = node!(|input| (low: u32, high) {
            runs.fetch_add(1, Ordering::SeqCst);
            emit { low: *input.get() % by, high: *input.get() / by };
        }, { key: 0u8 });
        Some((split.low.clone(), split.high.clone()))
    });
    lithia::flush().await;
    let (low, high): TwoDerived = (*made.get()).clone().expect("made");
    assert_eq!((*low.get(), *high.get(), count(&runs)), (4, 3, 1));
    rerun.set(1);
    lithia::flush().await;
    assert_eq!(count(&runs), 1, "the same captures rerun nothing");
    base.set(8);
    lithia::flush().await;
    assert_eq!((*low.get(), *high.get(), count(&runs)), (2, 4, 2));
    input.set(17);
    lithia::flush().await;
    assert_eq!((*low.get(), *high.get(), count(&runs)), (1, 2, 3));
}

/// An async body and an async block, whose outputs are written as they run.
#[lithia::test]
async fn a_refreshed_async_body_feeds_the_same_outputs() {
    let base: SourceHandle<u32> = node!(1);
    let input: SourceHandle<u32> = node!(3);
    let made: DerivedHandle<Option<SourceAndDerived>> = node!(|base| {
        let by: u32 = *base.get();
        let block = node!((sum) async {
            tokio::task::yield_now().await;
            emit { sum: by + 1 };
        }, { key: 0u8 });
        let body = node!(async |input| (product) {
            tokio::task::yield_now().await;
            emit { product: *input.get() * by };
        }, { key: 1u8 });
        Some((block.sum.clone(), body.product.clone()))
    });
    lithia::flush().await;
    let (sum, product): SourceAndDerived = (*made.get()).clone().expect("made");
    until(|| *sum.get() == 2 && *product.get() == 3).await;
    base.set(5);
    until(|| *sum.get() == 6 && *product.get() == 15).await;
}

/// A refresh drops what the replaced block handed an output and awaits what the new one does, while a value written from
/// outside is awaited on where the new block leaves its output alone.
#[lithia::test]
async fn a_refresh_drops_the_loads_of_the_replaced_block_alone() {
    let round: SourceHandle<usize> = node!(0);
    let gates: [Arc<Notify>; 2] = std::array::from_fn(|_: usize| Arc::new(Notify::new()));
    let made: DerivedHandle<Option<TwoSources>> = node!(|round| {
        let at: usize = *round.get();
        let gate: Arc<Notify> = gates[at].clone();
        let pair = node!((loaded, other: u32) {
            emit { loaded: once(gate.clone(), at as u32 + 10) };
            if at == 0 {
                emit { other: 1 };
            }
        }, { key: 0u8 });
        Some((pair.loaded.clone(), pair.other.clone()))
    });
    lithia::flush().await;
    let (loaded, other): TwoSources = (*made.get()).clone().expect("made");
    let outside: Arc<Notify> = Arc::new(Notify::new());
    other.load(once(outside.clone(), 7));
    until(|| *loaded.state().get() == State::Pending && *other.state().get() == State::Pending).await;
    round.set(1);
    lithia::flush().await;
    gates[0].notify_one();
    gates[1].notify_one();
    until(|| *loaded.state().get() == State::Ready).await;
    assert_eq!(*loaded.get(), 11);
    outside.notify_one();
    until(|| *other.state().get() == State::Ready).await;
    assert_eq!(*other.get(), 7);
}

/// What the replaced block handed an output that the new one leaves alone still comes: only a write drops a load.
#[lithia::test]
async fn a_load_of_the_replaced_block_lands_where_the_new_block_emits_nothing() {
    let round: SourceHandle<u32> = node!(1);
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let made: DerivedHandle<Option<TwoSources>> = node!(|round| {
        let at: u32 = *round.get();
        let pair = node!((loaded: u32, other) {
            if at == 1 {
                emit { loaded: once(gate.clone(), at * 10) };
            }
            emit { other: at };
        }, { key: 0u8 });
        Some((pair.loaded.clone(), pair.other.clone()))
    });
    lithia::flush().await;
    let (loaded, other): TwoSources = (*made.get()).clone().expect("made");
    round.set(2);
    lithia::flush().await;
    assert_eq!((*other.get(), *loaded.state().get()), (2, State::Pending));
    gate.notify_one();
    until(|| *loaded.state().get() == State::Ready).await;
    assert_eq!(*loaded.get(), 10);
}

/// A block that emits an output a value, then one to await, leaves it both as it refreshes the node: the first is shown
/// until the second is there.
#[lithia::test]
async fn a_refresh_writes_a_value_then_awaits_the_load_emitted_after_it() {
    let round: SourceHandle<u32> = node!(1);
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let made: DerivedHandle<Option<TwoSources>> = node!(|round| {
        let at: u32 = *round.get();
        let pair = node!((one, two: u32) {
            emit { one: at };
            emit { one: once(gate.clone(), at * 10) };
            emit { two: once(gate.clone(), at * 20) };
            emit { two: at };
        }, { key: 0u8 });
        Some((pair.one.clone(), pair.two.clone()))
    });
    lithia::flush().await;
    let (one, two): TwoSources = (*made.get()).clone().expect("made");
    for at in [1, 2] {
        round.set(at);
        until(|| *one.state().get() == State::Pending && *one.get() == at).await;
        gate.notify_one();
        until(|| *one.state().get() == State::Ready).await;
        assert_eq!((*one.get(), *two.get(), *two.state().get()), (at * 10, at, State::Ready));
    }
}

/// A write to an output drops the load a refresh handed it, though the block of another output still awaits its own.
#[lithia::test]
async fn a_write_drops_the_load_a_refresh_brought() {
    let round: SourceHandle<u32> = node!(0);
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let made: DerivedHandle<Option<TwoSources>> = node!(|round| {
        let at: u32 = *round.get();
        let pair = node!((one, two) {
            emit { one: once(gate.clone(), at + 1), two: once(gate.clone(), at + 2) };
        }, { key: 0u8 });
        Some((pair.one.clone(), pair.two.clone()))
    });
    lithia::flush().await;
    let (one, two): TwoSources = (*made.get()).clone().expect("made");
    round.set(10);
    lithia::flush().await;
    one.set(5);
    gate.notify_waiters();
    gate.notify_one();
    until(|| *two.state().get() == State::Ready).await;
    assert_eq!((*one.get(), *two.get()), (5, 12));
}

/// An output takes the comparator of the creation that reclaims its node, whether or not its body runs again.
#[lithia::test]
async fn an_output_of_a_reclaimed_node_takes_the_new_comparator() {
    let coarse: SourceHandle<bool> = node!(false);
    let picked: SourceHandle<u32> = node!(3);
    let made: DerivedHandle<Option<TwoSources>> = node!(|coarse, picked| {
        let (by_tens, value): (bool, u32) = (*coarse.get(), *picked.get());
        let pair = node!((a { equals: move |a: &u32, b: &u32| by_tens && a / 10 == b / 10 }, b) {
            emit { a: value, b: value };
        }, { key: 0u8 });
        Some((pair.a.clone(), pair.b.clone()))
    });
    lithia::flush().await;
    let (a, b): TwoSources = (*made.get()).clone().expect("made");
    coarse.set(true);
    lithia::flush().await;
    a.set(4);
    b.set(4);
    assert_eq!((*a.get(), *b.get()), (3, 4), "reclaimed unchanged, with the new comparator");
    coarse.set(false);
    picked.set(5);
    lithia::flush().await;
    assert_eq!((*a.get(), *b.get()), (5, 5), "what the block emits is compared by the new one");
}

/// Outputs with another `disposed` are another node's, and so are those of a node one of whose outputs is disposed of.
#[lithia::test]
async fn a_node_whose_outputs_differ_or_are_disposed_is_made_anew() {
    let masked: SourceHandle<bool> = node!(false);
    let rerun: SourceHandle<u32> = node!(0);
    let made: DerivedHandle<Option<TwoSources>> = node!(|masked, rerun| {
        let _ = rerun.get();
        let masked: bool = *masked.get();
        let pair =
            node!((a { disposed: if masked { MASK } else { FAIL } }, b) { emit { a: 1u32, b: 2u32 } }, { key: 0u8 });
        Some((pair.a.clone(), pair.b.clone()))
    });
    lithia::flush().await;
    let first: TwoSources = (*made.get()).clone().expect("made");
    rerun.set(1);
    lithia::flush().await;
    first.0.set(3);
    assert_eq!(*made.get().as_ref().as_ref().expect("made").0.get(), 3, "the same node");
    masked.set(true);
    lithia::flush().await;
    assert_eq!((*made.get().as_ref().as_ref().expect("made").0.get(), *first.0.get()), (1, 3), "another node");
    let second: TwoSources = (*made.get()).clone().expect("made");
    lithia::dispose(&second.0);
    rerun.set(2);
    lithia::flush().await;
    second.1.set(9);
    assert_eq!(
        (*made.get().as_ref().as_ref().expect("made").0.get(), *made.get().as_ref().as_ref().expect("made").1.get()),
        (1, 2),
        "a third node"
    );
}

/// Outputs with another `resilience` are another node's.
#[lithia::test]
async fn a_node_whose_output_has_another_resilience_is_made_anew() {
    let strict: SourceHandle<bool> = node!(false);
    let made: DerivedHandle<Option<SourceHandle<u32>>> = node!(|strict| {
        let strict: bool = *strict.get();
        let host = node!((a { resilience: if strict { NONE } else { COMPLETE } }) { emit { a: 1u32 } }, { key: 0u8 });
        Some(host.a.clone())
    });
    lithia::flush().await;
    let first: SourceHandle<u32> = (*made.get()).clone().expect("made");
    first.set(3);
    strict.set(true);
    lithia::flush().await;
    assert_eq!((*made.get().as_ref().as_ref().expect("made").get(), *first.get()), (1, 3), "another node");
}

/// One site in a generic function makes nodes whose outputs hold values of two types, each its own.
#[lithia::test]
async fn one_site_with_two_output_types_never_mixes_them() {
    fn keyed_output<T: Clone + Default + PartialEq + Send + Sync + 'static>(value: T) -> SourceHandle<T> {
        node!((it) { emit { it: value.clone() } }, { key: 0u8 }).it.clone()
    }
    let words: SourceHandle<bool> = node!(false);
    let made: DerivedHandle<NumberOrText> = node!(|words| match *words.get() {
        false => (Some(keyed_output(4u32)), None),
        true => (None, Some(keyed_output("four".to_owned()))),
    });
    lithia::flush().await;
    assert_eq!(*made.get().0.as_ref().expect("a number").get(), 4);
    words.set(true);
    lithia::flush().await;
    assert_eq!(*made.get().1.as_ref().expect("a word").get(), "four");
}
