// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Keyed nodes: holdover, reclaiming and refreshing across a creator's runs (spec §10.1, Keyed nodes).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use lithia::{Accessor, DerivedHandle, Ref, SourceHandle, node};

fn count(counter: &AtomicU32) -> u32 {
    counter.load(Ordering::SeqCst)
}

#[lithia::test]
async fn the_holdover_keeps_a_handleless_child_until_its_creator_stops_making_it() {
    let make: SourceHandle<bool> = node!(true);
    let tick: SourceHandle<u32> = node!(0);
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let base: usize = lithia::testing::live_nodes().await;
    let _creator: DerivedHandle<()> = node!(|make| {
        if *make.get() {
            node!(
                |tick| {
                    let _ = tick.get();
                    runs.fetch_add(1, Ordering::SeqCst);
                },
                { key: 0u8 },
            );
        }
    });
    lithia::flush().await;
    assert_eq!((count(&runs), lithia::testing::live_nodes().await), (1, base + 2));
    make.set(true);
    lithia::flush().await;
    // Reclaimed with equal captures: no rerun, no new node.
    assert_eq!((count(&runs), lithia::testing::live_nodes().await), (1, base + 2));
    tick.set(1);
    lithia::flush().await;
    assert_eq!(count(&runs), 2);
    make.set(false);
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 1);
    tick.set(2);
    lithia::flush().await;
    assert_eq!(count(&runs), 2);
}

#[lithia::test]
async fn disposing_the_creator_frees_its_keyed_children() {
    let rows: SourceHandle<Vec<u32>> = node!(vec![1, 2, 3]);
    let base: usize = lithia::testing::live_nodes().await;
    let list: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|rows| rows
        .get()
        .iter()
        .map(|id: &u32| node!(*id * 10, { key: *id }))
        .collect::<Vec<SourceHandle<u32>>>());
    lithia::flush().await;
    rows.set(vec![3, 1]);
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 3);
    lithia::dispose(&list);
    drop(list);
    assert_eq!(lithia::testing::live_nodes().await, base);
}

#[lithia::test]
async fn disposing_a_creator_mid_run_frees_its_holdover() {
    let make: SourceHandle<bool> = node!(true);
    let gate: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let parked: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let base: usize = lithia::testing::live_nodes().await;
    let creator: DerivedHandle<()> = node!(async |make| {
        if *make.get() {
            node!(1u32, { key: 0u8 });
        } else {
            parked.fetch_add(1, Ordering::SeqCst);
            gate.notified().await;
        }
    });
    lithia::flush().await;
    lithia::testing::settled(&creator).await;
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    make.set(false);
    lithia::flush().await;
    while count(&parked) == 0 {
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }
    // The parked run did not reclaim the child, which waits in the holdover.
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    lithia::dispose(&creator);
    assert_eq!(lithia::testing::live_nodes().await, base);
}

#[lithia::test]
async fn a_scoped_keyed_child_is_never_reclaimed() {
    let tick: SourceHandle<u32> = node!(0);
    let rerun: SourceHandle<u32> = node!(0);
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let holder: DerivedHandle<Option<DerivedHandle<u32>>> = node!(|rerun| {
        let _ = rerun.get();
        Some(
            node!(
                |tick| {
                    runs.fetch_add(1, Ordering::SeqCst);
                    *tick.get()
                },
                { key: 0u8 },
            )
            .scoped(),
        )
    });
    lithia::flush().await;
    rerun.set(1);
    lithia::flush().await;
    let _ = holder.get();
    // Scoped, it left the generation, so the second run created a node of its own.
    assert_eq!(count(&runs), 2);
}

#[lithia::test]
async fn a_new_write_target_makes_a_new_node() {
    let x: SourceHandle<u32> = node!(0);
    let y: SourceHandle<u32> = node!(0);
    let to_x: SourceHandle<bool> = node!(true);
    let tick: SourceHandle<u32> = node!(0);
    let firsts: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let writer: DerivedHandle<Option<DerivedHandle<()>>> = node!(|to_x| {
        let target: SourceHandle<u32> = if *to_x.get() { x.clone() } else { y.clone() };
        Some(node!(
            |tick| {
                if *tick.get() == 0 {
                    firsts.fetch_add(1, Ordering::SeqCst);
                }
                target.set(*tick.get());
            },
            { key: 0u8 },
        ))
    });
    lithia::flush().await;
    let first: DerivedHandle<()> = (*writer.get()).clone().expect("writer");
    to_x.set(false);
    lithia::flush().await;
    // Its body would write `y` now, a node it has no edge to: a new node took the key, and the
    // first one, held here, still writes `x`.
    assert_eq!(count(&firsts), 2);
    tick.set(5);
    lithia::flush().await;
    assert_eq!((*x.get(), *y.get()), (5, 5));
    drop(first);
}

#[lithia::test]
async fn a_swapped_read_handle_reruns_the_same_node() {
    let a: SourceHandle<u32> = node!(1);
    let b: SourceHandle<u32> = node!(2);
    let use_a: SourceHandle<bool> = node!(true);
    let tick: SourceHandle<u32> = node!(0);
    let shown: DerivedHandle<Option<DerivedHandle<u32>>> = node!(|use_a| {
        let source: SourceHandle<u32> = if *use_a.get() { a.clone() } else { b.clone() };
        Some(node!(|tick| *source.get() + *tick.get(), { key: 0u8 }))
    });
    lithia::flush().await;
    let first: DerivedHandle<u32> = (*shown.get()).clone().expect("shown");
    assert_eq!(*first.get(), 1);
    use_a.set(false);
    lithia::flush().await;
    // The capture changed, the node did not: the handle taken before now reads `b`.
    assert_eq!(*first.get(), 2);
}

/// Two outputs of one host-node are two nodes to change detection, as to whoever uses them (spec §3.7 rule 1, §4.7).
#[lithia::test]
async fn a_swapped_output_of_one_host_node_reruns_the_same_node() {
    let pair = node!((low, high) { emit { low: 1u32, high: 2u32 } });
    let use_low: SourceHandle<bool> = node!(true);
    let tick: SourceHandle<u32> = node!(0);
    let shown: DerivedHandle<Option<DerivedHandle<u32>>> = node!(|use_low| {
        let source: SourceHandle<u32> = if *use_low.get() { pair.low.clone() } else { pair.high.clone() };
        Some(node!(|tick| *source.get() + *tick.get(), { key: 0u8 }))
    });
    lithia::flush().await;
    let first: DerivedHandle<u32> = (*shown.get()).clone().expect("shown");
    assert_eq!(*first.get(), 1);
    use_low.set(false);
    lithia::flush().await;
    assert_eq!(*first.get(), 2);
}

/// A dependency moved to another output of one host-node reads other sub-nodes of the same parent, which the
/// parent's subscriber entry names: a new node takes the key, and it reruns on the output it reads (spec §10.1).
#[lithia::test]
async fn a_dependency_moved_to_another_output_of_one_host_node_makes_a_new_node() {
    let pair = node!((low, high) { emit { low: 1u32, high: 2u32 } });
    let use_low: SourceHandle<bool> = node!(true);
    let shown: DerivedHandle<Option<DerivedHandle<u32>>> = node!(|use_low| {
        let source: SourceHandle<u32> = if *use_low.get() { pair.low.clone() } else { pair.high.clone() };
        Some(node!(|source| *source.get(), { key: 0u8 }))
    });
    lithia::flush().await;
    let first: DerivedHandle<u32> = (*shown.get()).clone().expect("shown");
    use_low.set(false);
    lithia::flush().await;
    let second: DerivedHandle<u32> = (*shown.get()).clone().expect("shown");
    assert_eq!(*second.get(), 2);
    pair.high.set(3);
    lithia::flush().await;
    assert_eq!(*second.get(), 3, "the node reading `high` reruns when it changes");
    assert_ne!(first.id(), second.id());
    drop(first);
}

lithia::__lita_access!("15fc9ad9");

/// Two sub-nodes of a pair: value 0 for `.0`, value 1 for `.1`.
fn pair_diff(old: &(u32, u32), new: &(u32, u32)) -> lithia_access::SubNodeSet {
    let first: lithia_access::SubNodeSet =
        if old.0 != new.0 { lithia_access::SubNode::part(0).into() } else { lithia_access::SubNodeSet::EMPTY };
    if old.1 != new.1 { first.with(lithia_access::SubNode::part(1)) } else { first }
}

/// Masks a crate gives a keyed node are compared when a creation refreshes it: told to read another sub-node of its
/// parent, it is made anew (spec §7.6, Access; §10.1, Keyed nodes).
#[lithia::test]
async fn a_keyed_node_a_crate_gives_other_masks_is_made_anew() {
    use lithia_access::{Options, SubNode};
    let pair: SourceHandle<(u32, u32)> =
        node!((1, 2), { __layer: |o: Options<(u32, u32)>| lithia_access::sub_nodes(o, 2, pair_diff) });
    let use_first: SourceHandle<bool> = node!(true);
    let shown: DerivedHandle<Option<DerivedHandle<u32>>> = node!(|use_first| {
        let first: bool = *use_first.get();
        let at: u8 = if first { 0 } else { 1 };
        Some(node!(
            |pair| if *first { pair.get().0 } else { pair.get().1 },
            { key: 0u8, __layer: move |o: Options<u32>| lithia_access::reads(o, &[&[SubNode::part(at)]]) },
        ))
    });
    lithia::flush().await;
    use_first.set(false);
    lithia::flush().await;
    let second: DerivedHandle<u32> = (*shown.get()).clone().expect("shown");
    assert_eq!(*second.get(), 2);
    pair.set((1, 5));
    lithia::flush().await;
    assert_eq!(*second.get(), 5, "the node told to read `.1` reruns when it changes");
}

/// A keyed node is reclaimed if what a crate says it reads, or that it says nothing, is the same as when it was made.
#[lithia::test]
async fn a_keyed_node_is_reclaimed_only_where_a_crate_reads_for_it_as_before() {
    use lithia_access::{Options, SubNode};
    let pair: SourceHandle<(u32, u32)> =
        node!((1, 2), { __layer: |o: Options<(u32, u32)>| lithia_access::sub_nodes(o, 2, pair_diff) });
    let at: SourceHandle<u8> = node!(9);
    let tick: SourceHandle<u32> = node!(0);
    let shown: DerivedHandle<Option<DerivedHandle<u32>>> = node!(|at, tick| {
        let _ = tick.get();
        let at: u8 = *at.get();
        Some(node!(
            |pair| pair.get().0,
            // No masks given at 9, and a mask of that value's sub-node otherwise.
            { key: 0u8, __layer: move |o: Options<u32>| {
                if at == 9 { o } else { lithia_access::reads(o, &[&[SubNode::part(at)]]) }
            } },
        ))
    });
    lithia::flush().await;
    let mut ids: Vec<lithia::NodeId> = vec![(*shown.get()).as_ref().expect("shown").id()];
    for (round, at_round) in [9u8, 0, 0, 9, 9, 1].into_iter().enumerate() {
        at.set(at_round);
        tick.set(u32::try_from(round).unwrap() + 1);
        lithia::flush().await;
        ids.push((*shown.get()).as_ref().expect("shown").id());
    }
    // Nothing given again, masks given where there were none, the same masks again, none where some were given, none
    // again, other ones.
    let renewed: Vec<bool> = ids.windows(2).map(|ids: &[lithia::NodeId]| ids[0] != ids[1]).collect();
    assert_eq!(renewed, [false, true, false, true, false, true]);
}

#[derive(Clone, PartialEq)]
struct Label {
    name: String,
}

impl Label {
    fn node(&self, tick: &SourceHandle<u32>, runs: &Arc<AtomicU32>) -> DerivedHandle<String> {
        let tick: SourceHandle<u32> = tick.clone();
        let runs: Arc<AtomicU32> = runs.clone();
        node!(
            |tick| {
                runs.fetch_add(1, Ordering::SeqCst);
                format!("{}{}", self.name, tick.get())
            },
            { key: 0u8 },
        )
    }
}

#[lithia::test]
async fn self_is_compared_by_value() {
    let label: Label = Label { name: "n".to_string() };
    let tick: SourceHandle<u32> = node!(0);
    let rerun: SourceHandle<u32> = node!(0);
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let made: DerivedHandle<Option<DerivedHandle<String>>> = node!(|rerun| {
        let _ = rerun.get();
        Some(label.node(tick, runs))
    });
    lithia::flush().await;
    rerun.set(1);
    lithia::flush().await;
    assert_eq!(count(&runs), 1);
    assert_eq!(*(*made.get()).clone().expect("made").get(), "n0");
}

fn keyed_source<T: Clone + PartialEq + Send + Sync + 'static>(value: T) -> SourceHandle<T> {
    node!(value, { key: 0u8 })
}

#[lithia::test]
async fn one_site_with_two_value_types_never_mixes_them() {
    let rerun: SourceHandle<u32> = node!(0);
    let pair: DerivedHandle<Option<(SourceHandle<u32>, SourceHandle<String>)>> = node!(|rerun| {
        // The second run creates them the other way round, so only the value type tells them apart.
        if *rerun.get() == 0 {
            let number: SourceHandle<u32> = keyed_source(1u32);
            Some((number, keyed_source("x".to_string())))
        } else {
            let text: SourceHandle<String> = keyed_source("x".to_string());
            Some((keyed_source(1u32), text))
        }
    });
    lithia::flush().await;
    let (number, text): (SourceHandle<u32>, SourceHandle<String>) = (*pair.get()).clone().expect("pair");
    let (number_value, text_value): (Ref<u32>, Ref<String>) = (number.get(), text.get());
    rerun.set(1);
    lithia::flush().await;
    assert!(pair.node.state().get() == lithia::State::Ready);
    let (again_number, again_text): (SourceHandle<u32>, SourceHandle<String>) = (*pair.get()).clone().expect("pair");
    assert!(Ref::ptr_eq(&number_value, &again_number.get()));
    assert!(Ref::ptr_eq(&text_value, &again_text.get()));
}

#[lithia::test]
async fn keys_of_other_sites_never_meet() {
    let rerun: SourceHandle<u32> = node!(0);
    let made: DerivedHandle<Option<(SourceHandle<u32>, SourceHandle<u32>)>> = node!(|rerun| {
        let _ = rerun.get();
        Some((node!(1u32, { key: 0u8 }), node!(2u32, { key: 0u8 })))
    });
    lithia::flush().await;
    rerun.set(1);
    lithia::flush().await;
    let (one, two): (SourceHandle<u32>, SourceHandle<u32>) = (*made.get()).clone().expect("made");
    assert_eq!((*one.get(), *two.get()), (1, 2));
}

#[lithia::test]
async fn a_different_shape_makes_a_new_node() {
    let strict: SourceHandle<bool> = node!(true);
    let rerun: SourceHandle<u32> = node!(0);
    let tick: SourceHandle<u32> = node!(0);
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let _creator: DerivedHandle<()> = node!(|strict, rerun| {
        let _ = rerun.get();
        node!(
            |tick| {
                let _ = tick.get();
                runs.fetch_add(1, Ordering::SeqCst);
            },
            { key: 0u8, resilience: if *strict.get() { NONE } else { PARTIAL } },
        );
    });
    lithia::flush().await;
    assert_eq!(count(&runs), 1);
    rerun.set(1);
    lithia::flush().await;
    // Same captures, same policies: reclaimed without a run.
    assert_eq!(count(&runs), 1);
    strict.set(false);
    lithia::flush().await;
    // Same captures, other resilience: a new node, which runs.
    assert_eq!(count(&runs), 2);
}

#[lithia::test]
async fn a_reclaimed_node_takes_the_new_comparator() {
    let input: SourceHandle<u32> = node!(0);
    let coarse: SourceHandle<bool> = node!(false);
    let made: DerivedHandle<Option<DerivedHandle<u32>>> = node!(|coarse| {
        let by_tens: bool = *coarse.get();
        Some(node!(|input| *input.get(), { key: 0u8, equals: move |a: &u32, b: &u32| by_tens && a / 10 == b / 10 }))
    });
    lithia::flush().await;
    let child: DerivedHandle<u32> = (*made.get()).clone().expect("made");
    coarse.set(true);
    lithia::flush().await;
    // Reclaimed unchanged, with the comparator that compares by tens: 5 equals 0.
    assert!(Ref::ptr_eq(&child.get(), &(*made.get()).clone().expect("made").get()));
    input.set(5);
    lithia::flush().await;
    assert_eq!(*child.get(), 0);
    input.set(12);
    lithia::flush().await;
    assert_eq!(*child.get(), 12);
}

/// A run under way as its node is reclaimed, whose value, 5, the new comparator finds equal to the node's 0 (spec §10.1).
async fn a_run_under_way_as_its_node_is_reclaimed(emits: bool) {
    // Statics, so the child's body captures nothing and the reclaim leaves the node as it is.
    static HELD: tokio::sync::Notify = tokio::sync::Notify::const_new();
    static RESUME: tokio::sync::Notify = tokio::sync::Notify::const_new();
    static RECLAIMED: tokio::sync::Notify = tokio::sync::Notify::const_new();
    async fn hold(value: u32) -> u32 {
        if value != 0 {
            HELD.notify_one();
            RESUME.notified().await;
        }
        value
    }
    let input: SourceHandle<u32> = node!(0);
    let coarse: SourceHandle<bool> = node!(false);
    let made: DerivedHandle<Option<DerivedHandle<u32>>> = node!(|coarse| {
        let by_tens: bool = *coarse.get();
        let equals = move |a: &u32, b: &u32| by_tens && a / 10 == b / 10;
        let child: DerivedHandle<u32> = if *emits {
            node!(
                |input| {
                    let held = hold(*input.get());
                    async move { emit { node: held.await } }
                },
                { key: 0u8, equals: equals }
            )
        } else {
            node!(|input| hold(*input.get()), { key: 0u8, equals: equals })
        };
        if by_tens {
            RECLAIMED.notify_one();
        }
        Some(child)
    });
    lithia::flush().await;
    let child: DerivedHandle<u32> = (*made.get()).clone().expect("made");
    input.set(5);
    HELD.notified().await;
    coarse.set(true);
    // Neither node settles while the child's run is held.
    RECLAIMED.notified().await;
    RESUME.notify_one();
    lithia::testing::settled(&child).await;
    assert_eq!(*child.get(), 0);
}

#[lithia::test]
async fn a_run_under_way_as_its_node_is_reclaimed_compares_with_the_new_comparator() {
    a_run_under_way_as_its_node_is_reclaimed(false).await;
    a_run_under_way_as_its_node_is_reclaimed(true).await;
}

#[lithia::test]
async fn a_refreshed_source_is_written_with_the_new_comparator() {
    let config: SourceHandle<(bool, u32)> = node!((false, 5));
    let made: DerivedHandle<Option<SourceHandle<u32>>> = node!(|config| {
        let (by_tens, value): (bool, u32) = *config.get();
        Some(node!(value, { key: 0u8, equals: move |a: &u32, b: &u32| by_tens && a / 10 == b / 10 }))
    });
    lithia::flush().await;
    // The value changes along with the comparator: 0 is written with the new one, which finds it
    // equal to 5, so the node keeps 5.
    config.set((true, 0));
    lithia::flush().await;
    assert_eq!(*(*made.get()).clone().expect("made").get(), 5);
}

/// The source a [`WritingKey`] writes from another thread the first time it is compared.
static WRITTEN_BY_KEY: std::sync::OnceLock<SourceHandle<u32>> = std::sync::OnceLock::new();
static KEY_WROTE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A key whose comparison waits for a write to its creator's parent on another thread.
struct WritingKey(u32);

impl std::hash::Hash for WritingKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

impl PartialEq for WritingKey {
    fn eq(&self, other: &WritingKey) -> bool {
        if !KEY_WROTE.swap(true, Ordering::SeqCst)
            && let Some(input) = WRITTEN_BY_KEY.get()
        {
            let input: SourceHandle<u32> = input.clone();
            std::thread::spawn(move || input.update(|n: &u32| n + 1)).join().unwrap();
        }
        self.0 == other.0
    }
}

impl Eq for WritingKey {}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_key_comparison_runs_outside_the_creators_lock() {
    let input: SourceHandle<u32> = node!(0);
    let _ = WRITTEN_BY_KEY.set(input.clone());
    let tick: SourceHandle<u32> = node!(0);
    let child_runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let creator: DerivedHandle<u32> = node!(|input| {
        let _child: DerivedHandle<()> = node!(
            |tick| {
                let _ = tick.get();
                child_runs.fetch_add(1, Ordering::SeqCst);
            },
            { key: WritingKey(7) },
        );
        *input.get()
    });
    lithia::flush().await;
    input.set(10); // the rerun reclaims the child, comparing its key, which writes `input` again
    let flushed: Result<(), tokio::time::error::Elapsed> =
        tokio::time::timeout(std::time::Duration::from_secs(5), lithia::flush()).await;
    assert!(flushed.is_ok(), "a write waited on by a key comparison deadlocked against the creator's lock");
    lithia::testing::settled(&creator).await;
    assert_eq!(*creator.get(), 11);
    assert_eq!(count(&child_runs), 1, "the child was reclaimed each time");
}

/// A key whose values all hash alike, so only equality tells two of them apart.
#[derive(PartialEq, Eq)]
struct Colliding(u32);

impl std::hash::Hash for Colliding {
    fn hash<H: std::hash::Hasher>(&self, _state: &mut H) {}
}

#[lithia::test]
async fn keys_that_hash_alike_name_lineages_of_their_own() {
    let _ = lithia_test::events();
    let go: SourceHandle<u32> = node!(0);
    let shared: SourceHandle<u32> = node!(0);
    let out: SourceHandle<u32> = node!(0);
    let _creator: DerivedHandle<()> = node!(|go| {
        for first in [true, false] {
            // The second runs on the first's write; with one lineage for both, it would be cut.
            let input: Accessor<u32> = if first { go.accessor() } else { shared.accessor() };
            node!(
                |input| {
                    if *first {
                        shared.set(*input.get() + 1);
                    } else {
                        out.set(*input.get() * 10);
                    }
                },
                { key: Colliding(u32::from(first)) },
            );
        }
    });
    lithia::flush().await;
    go.set(5);
    lithia::testing::settled(&go).await;
    assert_eq!((*shared.get(), *out.get()), (6, 60));
    let here: &str = "keys_that_hash_alike_name_lineages_of_their_own";
    let cut: Option<lithia_test::Captured> =
        lithia_test::find(tracing::Level::DEBUG, &["a cycle cut an effect", here], Duration::from_millis(200)).await;
    assert!(cut.is_none(), "{cut:?}");
}

/// A key that counts the values made and dropped; it compares and hashes by its number alone.
struct CountedKey(u32, Arc<(AtomicU32, AtomicU32)>);

impl CountedKey {
    fn new(number: u32, counts: &Arc<(AtomicU32, AtomicU32)>) -> CountedKey {
        counts.0.fetch_add(1, Ordering::SeqCst);
        CountedKey(number, counts.clone())
    }
}

impl PartialEq for CountedKey {
    fn eq(&self, other: &CountedKey) -> bool {
        self.0 == other.0
    }
}

impl Eq for CountedKey {}

impl std::hash::Hash for CountedKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

impl Drop for CountedKey {
    fn drop(&mut self) {
        self.1.1.fetch_add(1, Ordering::SeqCst);
    }
}

#[lithia::test]
async fn keys_a_creator_stops_making_are_let_go_of() {
    let keys: SourceHandle<u32> = node!(0);
    let counts: Arc<(AtomicU32, AtomicU32)> = Arc::new((AtomicU32::new(0), AtomicU32::new(0)));
    let made: Arc<(AtomicU32, AtomicU32)> = counts.clone();
    let _creator: DerivedHandle<()> = node!(|keys| {
        let number: u32 = *keys.get();
        node!(
            |keys| {
                let _ = keys.get();
            },
            { key: CountedKey::new(number, made) },
        );
    });
    lithia::flush().await;
    for number in 1..=12 {
        keys.set(number); // a key the creator never made before; the one before it is made no more
        lithia::flush().await;
    }
    let _ = lithia::testing::live_nodes().await;
    let live: u32 = counts.0.load(Ordering::SeqCst) - counts.1.load(Ordering::SeqCst);
    assert!(live <= 4, "{live} of {} keys still held", counts.0.load(Ordering::SeqCst));
}

/// A service with no `PartialEq`: captured in an `Arc`, it compares by pointer.
struct Service(u32);

#[lithia::test]
async fn a_keyed_node_reruns_when_a_captured_arc_is_another_one() {
    let config: SourceHandle<Arc<Service>> = node!(Arc::new(Service(1)));
    let tick: SourceHandle<u32> = node!(0);
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let _creator: DerivedHandle<Vec<DerivedHandle<u32>>> = node!(|config| {
        let shared: Arc<Service> = (*config.get()).clone();
        vec![node!(
            |tick| {
                let _ = tick.get();
                runs.fetch_add(1, Ordering::SeqCst);
                shared.0
            },
            { key: 0u8 },
        )]
    });
    lithia::flush().await;
    assert_eq!(count(&runs), 1);
    let same: Arc<Service> = (*config.get()).clone();
    config.set(same); // the same `Arc`: the reclaimed node does not rerun
    lithia::flush().await;
    assert_eq!(count(&runs), 1);
    config.set(Arc::new(Service(1))); // another `Arc`, though alike
    lithia::flush().await;
    assert_eq!(count(&runs), 2);
}

/// A key that notes the thread it drops on; compares and hashes by its number alone.
struct KeyDropsWhere(u32, Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>>);

impl PartialEq for KeyDropsWhere {
    fn eq(&self, other: &KeyDropsWhere) -> bool {
        self.0 == other.0
    }
}

impl Eq for KeyDropsWhere {}

impl std::hash::Hash for KeyDropsWhere {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

impl Drop for KeyDropsWhere {
    fn drop(&mut self) {
        self.1.lock().unwrap().push(std::thread::current().id());
    }
}

/// A released key drops on the thread that runs its creator, once that thread holds no lithia lock (spec §10.3).
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn keys_drop_on_the_thread_that_runs_their_creator() {
    let threads: Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
    let keys: SourceHandle<u32> = node!(0);
    let noted: Arc<std::sync::Mutex<Vec<std::thread::ThreadId>>> = threads.clone();
    let _creator: DerivedHandle<()> = node!(|keys| {
        let number: u32 = *keys.get();
        node!(
            |keys| {
                let _ = keys.get();
            },
            { key: KeyDropsWhere(number, noted.clone()) },
        );
    });
    lithia::flush().await;
    for number in 1..=6 {
        keys.set(number); // the creator runs here, on the only worker, and lets go of the key before
        lithia::flush().await;
    }
    let _ = lithia::testing::live_nodes().await;
    let here: std::thread::ThreadId = std::thread::current().id();
    let dropped: Vec<std::thread::ThreadId> = threads.lock().unwrap().clone();
    assert!(dropped.len() >= 5, "{dropped:?}");
    assert!(dropped.iter().all(|thread: &std::thread::ThreadId| *thread == here), "{dropped:?}");
}

#[lithia::test]
async fn a_keyed_child_ready_before_its_creator_decides_runs_once_its_creator_keeps_it() {
    let a: SourceHandle<u32> = node!(0);
    let b: SourceHandle<u32> = node!(0);
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let creator: DerivedHandle<Vec<DerivedHandle<u32>>> = node!(|a| {
        let _ = a.get();
        vec![node!(
            |b| {
                runs.fetch_add(1, Ordering::SeqCst);
                *b.get()
            },
            { key: 0u8 },
        )]
    });
    lithia::flush().await;
    // One batch: the child is ready for `b` while its creator has yet to decide on it for `a`.
    a.set(1);
    b.set(7);
    lithia::flush().await;
    assert_eq!(*creator.get()[0].get(), 7);
    assert_eq!(count(&runs), 2, "it waited for its creator, then ran once");
}

/// A latch a synchronous body blocks its worker on until the test opens it, or drops its `OpenOnDrop`.
#[derive(Default)]
struct Latch(std::sync::Mutex<bool>, std::sync::Condvar);

impl Latch {
    fn wait(&self) {
        let mut open: std::sync::MutexGuard<'_, bool> = self.0.lock().unwrap();
        while !*open {
            open = self.1.wait(open).unwrap();
        }
    }

    fn open(&self) {
        *self.0.lock().unwrap() = true;
        self.1.notify_all();
    }
}

/// Opens its latch when dropped, so a failing test leaves no worker blocked on it.
struct OpenOnDrop(Arc<Latch>);

impl Drop for OpenOnDrop {
    fn drop(&mut self) {
        self.0.open();
    }
}

/// A keyed async source refreshed while its block runs stays `Pending` once the old block has stopped, until the new
/// block delivers: the stopped block was replaced, not completed (spec §8; §10.1, Keyed nodes).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_restarted_block_leaves_its_node_pending_until_the_new_block_delivers() {
    let version: SourceHandle<u32> = node!(0);
    let started: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let deliver: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let refreshed: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let resume: Arc<Latch> = Arc::new(Latch::default());
    let _resume_on_exit: OpenOnDrop = OpenOnDrop(resume.clone());
    let creator: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|version| {
        let number: u32 = *version.get();
        let block: SourceHandle<u32> = node!(
            async {
                started.notify_one();
                deliver.notified().await;
                number * 10
            },
            { key: 0u8 },
        );
        if number == 1 {
            // The refresh has stopped the old block; the new one is seeded once this poll ends.
            refreshed.notify_one();
            // Blocking hands this worker's queue to another thread, so the stopped block, woken here, still ends.
            tokio::task::block_in_place(|| resume.wait());
        }
        vec![block]
    });
    lithia::flush().await;
    started.notified().await;
    let block: SourceHandle<u32> = creator.get()[0].clone();
    assert!(block.node.state().get() == lithia::State::Pending);
    version.set(1);
    refreshed.notified().await;
    // The old block's run has ended, and the new block has not started.
    lithia::testing::settled(&block).await;
    assert!(block.node.state().get() == lithia::State::Pending, "the stopped block completed nothing");
    assert_eq!(*block.get(), 0);
    resume.open();
    started.notified().await;
    assert!(block.node.state().get() == lithia::State::Pending);
    deliver.notify_one();
    lithia::testing::settled(&block).await;
    assert!(block.node.state().get() == lithia::State::Ready);
    assert_eq!(*block.get(), 10);
    assert_eq!(creator.get()[0].id(), block.id(), "the block was refreshed in place");
}

/// A keyed async source refreshed before its first block has started, by an effect that writes its creator's input in
/// the same step, runs the new block alone (spec §8; §10.1, Keyed nodes).
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn a_block_refreshed_before_it_started_is_replaced_by_the_new_one() {
    let version: SourceHandle<u32> = node!(0);
    let blocks: Arc<std::sync::Mutex<Vec<u32>>> = Arc::default();
    let creator: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|version| {
        let number: u32 = *version.get();
        vec![node!(
            async {
                blocks.lock().unwrap().push(*number);
                number * 10
            },
            { key: 0u8 },
        )]
    });
    let once: SourceHandle<()> = node!(());
    // The creator, this effect and the creator's rerun all run in the `flush` below, on the runtime's one thread, which
    // starts the block's task after them.
    let _writer: DerivedHandle<()> = node!(|once| {
        let _ = once.get();
        version.set(1);
    });
    lithia::flush().await;
    let block: SourceHandle<u32> = creator.get()[0].clone();
    lithia::testing::settled(&block).await;
    assert!(block.node.state().get() == lithia::State::Ready, "the new block ran");
    assert_eq!(*block.get(), 10);
    assert_eq!(*blocks.lock().unwrap(), [1], "the block it replaced never started");
}

/// A keyed async source whose creator's first run was superseded runs the block the next run brought once, though it
/// starts before that run has delivered its refresh (spec §10.1, Keyed nodes; Case BR).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_block_started_before_its_refresh_is_delivered_runs_once_and_delivers() {
    let version: SourceHandle<u32> = node!(0);
    let created: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let deliver: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let written: Arc<Latch> = Arc::new(Latch::default());
    let started: Arc<Latch> = Arc::new(Latch::default());
    let _exits: (OpenOnDrop, OpenOnDrop) = (OpenOnDrop(written.clone()), OpenOnDrop(started.clone()));
    let blocks: Arc<std::sync::Mutex<Vec<u32>>> = Arc::default();
    let creator: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|version| {
        let number: u32 = *version.get();
        let block: SourceHandle<u32> = node!(
            async {
                blocks.lock().unwrap().push(*number);
                started.open();
                deliver.notified().await;
                emit { node: number * 10 }
            },
            { key: 0u8 },
        );
        if number == 0 {
            created.notify_one();
            tokio::task::block_in_place(|| written.wait());
        } else {
            // The refreshed block starts for the first run's seed, before this poll's end delivers the refresh.
            tokio::task::block_in_place(|| started.wait());
        }
        vec![block]
    });
    created.notified().await;
    version.set(1);
    tokio::task::yield_now().await; // delivers the write, which supersedes the creator's first run
    written.open();
    lithia::flush().await;
    let block: SourceHandle<u32> = creator.get()[0].clone();
    assert!(block.node.state().get() == lithia::State::Pending);
    deliver.notify_one();
    lithia::testing::settled(&block).await;
    assert!(block.node.state().get() == lithia::State::Ready);
    assert_eq!(*block.get(), 10, "the block's item landed");
    assert_eq!(*blocks.lock().unwrap(), [1], "one block ran, once");
}

/// How the creator's run that replaces a block within its first poll ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReplacerEnds {
    Returns,
    Panics,
    Disposed,
}

/// How the first poll that a block was replaced in ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReplacedPoll {
    Returns,
    Suspends,
}

/// A block a keyed refresh replaces in its first poll shows nothing, returning or suspending: the node shows `before`,
/// error too, until the new block suspends, which delivers however its creator ends (spec §7.3 item 4, §7.6, §8).
async fn a_block_replaced_within_its_first_poll_shows_nothing(
    before: lithia::State,
    poll: ReplacedPoll,
    ends: ReplacerEnds,
) {
    let version: SourceHandle<u32> = node!(0);
    let polled: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let refreshed: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let started: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let deliver: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let replaced: Arc<Latch> = Arc::new(Latch::default());
    let resume: Arc<Latch> = Arc::new(Latch::default());
    let _exits: (OpenOnDrop, OpenOnDrop) = (OpenOnDrop(replaced.clone()), OpenOnDrop(resume.clone()));
    let creator: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|version| {
        let number: u32 = *version.get();
        let block: SourceHandle<u32> = node!(
            async {
                match *number {
                    0 => match *before {
                        lithia::State::Ready => {}
                        lithia::State::Failed => panic!("the first block fails"),
                        _ => std::future::pending::<()>().await,
                    },
                    1 => {
                        polled.notify_one();
                        tokio::task::block_in_place(|| replaced.wait());
                        if *poll == ReplacedPoll::Suspends {
                            std::future::pending::<()>().await;
                        }
                    }
                    _ => {
                        started.notify_one();
                        deliver.notified().await;
                    }
                }
                number * 10 + 5
            },
            { key: 0u8 },
        );
        if number == 2 {
            refreshed.notify_one();
            tokio::task::block_in_place(|| resume.wait());
            assert!(*ends != ReplacerEnds::Panics, "the creator fails once it has brought the new block");
        }
        vec![block]
    });
    lithia::flush().await;
    let block: SourceHandle<u32> = creator.get()[0].clone();
    let shows = |block: &SourceHandle<u32>| -> (lithia::State, bool, u32) {
        (*block.node.state().get(), block.node.error().get().is_some(), *block.get())
    };
    let held: (lithia::State, bool, u32) =
        (before, before == lithia::State::Failed, if before == lithia::State::Ready { 5 } else { 0 });
    lithia_test::until(|| shows(&block) == held).await;
    let states: Arc<std::sync::Mutex<Vec<lithia::State>>> = Arc::default();
    let _reader: DerivedHandle<()> = node!(|block.node.state() as state| states.lock().unwrap().push(*state.get()));
    lithia::flush().await;
    version.set(1);
    polled.notified().await;
    version.set(2);
    refreshed.notified().await;
    // The replaced block's first poll ends, while its creator's run still holds the refresh back.
    replaced.open();
    lithia::testing::settled(&block).await;
    assert_eq!(shows(&block), held, "the replaced block showed something");
    if ends == ReplacerEnds::Disposed {
        lithia::dispose(&creator);
        assert_eq!(shows(&block), held, "its creator's disposal showed something");
    }
    resume.open();
    started.notified().await;
    lithia_test::until(|| shows(&block) == (lithia::State::Pending, held.1, held.2)).await;
    deliver.notify_one();
    lithia_test::until(|| shows(&block) == (lithia::State::Ready, false, 25)).await;
    lithia::testing::settled(&block).await;
    let mut seen: Vec<lithia::State> = vec![before, lithia::State::Pending, lithia::State::Ready];
    seen.dedup();
    assert_eq!(*states.lock().unwrap(), seen, "the states its readers ran for");
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_ready_node_stays_ready_when_its_block_is_replaced_within_its_first_poll() {
    let (before, poll): (lithia::State, ReplacedPoll) = (lithia::State::Ready, ReplacedPoll::Returns);
    a_block_replaced_within_its_first_poll_shows_nothing(before, poll, ReplacerEnds::Returns).await;
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_ready_node_stays_ready_when_its_block_is_replaced_in_a_first_poll_that_suspends() {
    let (before, poll): (lithia::State, ReplacedPoll) = (lithia::State::Ready, ReplacedPoll::Suspends);
    a_block_replaced_within_its_first_poll_shows_nothing(before, poll, ReplacerEnds::Returns).await;
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_pending_node_stays_pending_when_its_block_is_replaced_within_its_first_poll() {
    let (before, poll): (lithia::State, ReplacedPoll) = (lithia::State::Pending, ReplacedPoll::Returns);
    a_block_replaced_within_its_first_poll_shows_nothing(before, poll, ReplacerEnds::Returns).await;
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_pending_node_stays_pending_when_its_block_is_replaced_in_a_first_poll_that_suspends() {
    let (before, poll): (lithia::State, ReplacedPoll) = (lithia::State::Pending, ReplacedPoll::Suspends);
    a_block_replaced_within_its_first_poll_shows_nothing(before, poll, ReplacerEnds::Returns).await;
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_failed_node_stays_failed_when_its_block_is_replaced_within_its_first_poll() {
    let (before, poll): (lithia::State, ReplacedPoll) = (lithia::State::Failed, ReplacedPoll::Returns);
    a_block_replaced_within_its_first_poll_shows_nothing(before, poll, ReplacerEnds::Returns).await;
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_failed_node_stays_failed_when_its_block_is_replaced_in_a_first_poll_that_suspends() {
    let (before, poll): (lithia::State, ReplacedPoll) = (lithia::State::Failed, ReplacedPoll::Suspends);
    a_block_replaced_within_its_first_poll_shows_nothing(before, poll, ReplacerEnds::Returns).await;
}

/// The new block comes though the run that brought it fails, or its creator is disposed of before that run's refresh is
/// delivered: nothing that waits for the node to settle or be `Ready` hangs (spec §9.1, §10.4).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_replaced_blocks_successor_comes_though_its_creator_fails_or_is_disposed() {
    for before in [lithia::State::Ready, lithia::State::Pending, lithia::State::Failed] {
        for poll in [ReplacedPoll::Returns, ReplacedPoll::Suspends] {
            for ends in [ReplacerEnds::Panics, ReplacerEnds::Disposed] {
                a_block_replaced_within_its_first_poll_shows_nothing(before, poll, ends).await;
            }
        }
    }
}

/// A block that feeds its own node lands no emit once a keyed refresh has replaced it, though it is still in its poll;
/// what it emitted before stays until the new block's emit (spec §3.6, §7.3 item 4, §8).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_replaced_block_that_feeds_its_node_lands_no_emit_after_its_refresh() {
    let version: SourceHandle<u32> = node!(0);
    let polled: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let refreshed: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let started: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let resume: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let replaced: Arc<Latch> = Arc::new(Latch::default());
    let _exit: OpenOnDrop = OpenOnDrop(replaced.clone());
    let creator: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|version| {
        let number: u32 = *version.get();
        let block: SourceHandle<u32> = node!(
            async {
                if *number == 0 {
                    emit { node: 1 };
                    polled.notify_one();
                    tokio::task::block_in_place(|| replaced.wait());
                    emit { node: 2 };
                } else {
                    started.notify_one();
                    resume.notified().await;
                    emit { node: 3 };
                }
            },
            { key: 0u8 },
        );
        if number == 1 {
            refreshed.notify_one();
        }
        vec![block]
    });
    polled.notified().await;
    let block: SourceHandle<u32> = creator.get()[0].clone();
    assert_eq!(*block.get(), 1);
    version.set(1);
    refreshed.notified().await;
    replaced.open();
    started.notified().await;
    assert_eq!(*block.get(), 1, "the replaced block's second emit was refused");
    resume.notify_one();
    lithia::testing::settled(&block).await;
    assert_eq!(*block.get(), 3);
    assert!(block.node.state().get() == lithia::State::Ready);
}

/// A keyed refresh that replaces a block leaves its node as it was until the new block's run suspends: `Ready` with
/// its last value if the block had emitted, as any rerun of a `Ready` node, else `Pending` (spec §7.3 item 4, §8).
async fn a_replaced_block_leaves_its_node_as_it_was(emitted: bool) {
    let before: (lithia::State, u32) = if emitted { (lithia::State::Ready, 7) } else { (lithia::State::Pending, 0) };
    let version: SourceHandle<u32> = node!(0);
    let started: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let deliver: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let refreshed: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let resume: Arc<Latch> = Arc::new(Latch::default());
    let _resume_on_exit: OpenOnDrop = OpenOnDrop(resume.clone());
    let creator: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|version| {
        let number: u32 = *version.get();
        let block: SourceHandle<u32> = node!(
            async {
                if *emitted && *number == 0 {
                    emit { node: 7 };
                }
                started.notify_one();
                deliver.notified().await;
                emit { node: number * 10 + 1 };
            },
            { key: 0u8 },
        );
        if number == 1 {
            // The refresh has stopped the old block; the new one is seeded once this poll ends.
            refreshed.notify_one();
            tokio::task::block_in_place(|| resume.wait());
        }
        vec![block]
    });
    lithia::flush().await;
    started.notified().await;
    let block: SourceHandle<u32> = creator.get()[0].clone();
    let shows = |block: &SourceHandle<u32>| -> (lithia::State, u32) { (*block.node.state().get(), *block.get()) };
    lithia_test::until(|| shows(&block) == before).await;
    version.set(1);
    refreshed.notified().await;
    // The old block's run has ended, and the new block has not started.
    lithia::testing::settled(&block).await;
    assert!(shows(&block) == before, "the stopped block changed nothing: {:?}", shows(&block));
    resume.open();
    started.notified().await;
    lithia_test::until(|| shows(&block) == (lithia::State::Pending, before.1)).await;
    deliver.notify_one();
    lithia::testing::settled(&block).await;
    assert!(shows(&block) == (lithia::State::Ready, 11));
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_block_that_had_emitted_leaves_its_node_ready_until_the_block_replacing_it_suspends() {
    a_replaced_block_leaves_its_node_as_it_was(true).await;
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_block_that_had_not_emitted_leaves_its_node_pending_when_it_is_replaced() {
    a_replaced_block_leaves_its_node_as_it_was(false).await;
}

/// A block a keyed refresh replaces while the value it emitted is being compared lands nothing: an item asks whether
/// its run is still the node's where the refresh swaps the block, once its comparator has run (spec §7.3 item 4, §8).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_block_replaced_while_its_value_is_compared_lands_nothing() {
    a_value_compared_as_its_block_is_replaced(false).await;
}

/// The same of a value the block handed over to be awaited (spec §3.7, §8).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_block_replaced_while_the_value_it_awaited_is_compared_lands_nothing() {
    a_value_compared_as_its_block_is_replaced(true).await;
}

/// Holds the comparison of a new value of 1 until `replaced` opens.
fn held_at_one(comparing: Arc<tokio::sync::Notify>, replaced: Arc<Latch>) -> impl Fn(&u32, &u32) -> bool {
    move |old: &u32, new: &u32| {
        if *new == 1 {
            comparing.notify_one();
            tokio::task::block_in_place(|| replaced.wait());
        }
        old == new
    }
}

async fn a_value_compared_as_its_block_is_replaced(awaited: bool) {
    let version: SourceHandle<u32> = node!(0);
    let comparing: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let refreshed: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let (replaced, resume): (Arc<Latch>, Arc<Latch>) = (Arc::default(), Arc::default());
    let _exits: (OpenOnDrop, OpenOnDrop) = (OpenOnDrop(replaced.clone()), OpenOnDrop(resume.clone()));
    let creator: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|version| {
        let number: u32 = *version.get();
        // The first block's value is held in its comparison until the refresh has replaced the block.
        let equals = held_at_one(comparing.clone(), replaced.clone());
        let block: SourceHandle<u32> = if *awaited {
            node!(async { number + 1 }, { key: 0u8, equals: equals })
        } else {
            node!(async { emit { node: number + 1 } }, { key: 0u8, equals: equals })
        };
        if number == 1 {
            // The refresh has replaced the block; the new one is seeded once this poll ends.
            refreshed.notify_one();
            tokio::task::block_in_place(|| resume.wait());
        }
        vec![block]
    });
    comparing.notified().await;
    let block: SourceHandle<u32> = creator.get()[0].clone();
    version.set(1);
    refreshed.notified().await;
    replaced.open();
    // The replaced block's run has ended, and the new block has not started.
    lithia::testing::settled(&block).await;
    assert_eq!(*block.get(), 0, "the replaced block's value landed after its refresh");
    assert!(block.node.state().get() == lithia::State::Pending, "the replaced block completed nothing");
    resume.open();
    lithia::testing::settled(&creator).await;
    lithia::testing::settled(&block).await;
    assert_eq!(*block.get(), 2);
    assert!(block.node.state().get() == lithia::State::Ready);
}

/// A failed node whose rerun is superseded within its first poll shows its failure until the run after it ends, never
/// `Ready` with an error (spec §3.4, §7.6).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_failed_nodes_superseded_rerun_never_shows_it_ready_with_its_error() {
    let input: SourceHandle<u32> = node!(0);
    let polled: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let (first, second): (Arc<Latch>, Arc<Latch>) = (Arc::default(), Arc::default());
    let _exits: (OpenOnDrop, OpenOnDrop) = (OpenOnDrop(first.clone()), OpenOnDrop(second.clone()));
    let failing: DerivedHandle<u32> = node!(|input| {
        let value: u32 = *input.get();
        assert!(value != 0, "the first run fails");
        polled.notify_one();
        tokio::task::block_in_place(|| if value == 1 { first.wait() } else { second.wait() });
        value
    });
    lithia::testing::settled(&failing).await;
    assert!(failing.node.state().get() == lithia::State::Failed);
    input.set(1);
    polled.notified().await;
    input.set(2);
    tokio::task::yield_now().await; // delivers the write, which supersedes the run
    first.open();
    polled.notified().await;
    let seen: (lithia::State, bool) = (*failing.node.state().get(), failing.node.error().get().is_some());
    second.open();
    lithia::testing::settled(&failing).await;
    assert!(seen == (lithia::State::Failed, true), "the superseded run showed {seen:?}");
    assert!(failing.node.state().get() == lithia::State::Ready && failing.node.error().get().is_none());
}

/// A value that notes its drop, then blocks the thread dropping it on a latch, if it has them.
struct StallsWhenDropped(u32, Option<(Arc<tokio::sync::Notify>, Arc<Latch>)>);

impl Drop for StallsWhenDropped {
    fn drop(&mut self) {
        if let Some((dropping, resume)) = &self.1 {
            dropping.notify_one();
            resume.wait();
        }
    }
}

/// A writer stalled once its write has landed, before it stops the block it overtook, leaves alone the block a keyed
/// refresh started meanwhile (spec §7.3 item 5, §8).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_stalled_writer_stops_only_the_block_its_write_overtook() {
    let version: SourceHandle<u32> = node!(0);
    let started: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let deliver: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let landed: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let resume: Arc<Latch> = Arc::new(Latch::default());
    let _resume_on_exit: OpenOnDrop = OpenOnDrop(resume.clone());
    let creator: DerivedHandle<Vec<SourceHandle<StallsWhenDropped>>> = node!(|version| {
        let number: u32 = *version.get();
        // The first value stalls the writer that replaces it: a write drops the old value before it stops the block.
        let first: StallsWhenDropped = StallsWhenDropped(0, (number == 0).then(|| (landed.clone(), resume.clone())));
        vec![node!(
            async {
                started.notify_one();
                deliver.notified().await;
                emit { node: StallsWhenDropped(number * 10, None) }
            },
            { key: 0u8, init: first },
        )]
    });
    lithia::flush().await;
    started.notified().await;
    let block: SourceHandle<StallsWhenDropped> = creator.get()[0].clone();
    let writer: std::thread::JoinHandle<()> = {
        let block: SourceHandle<StallsWhenDropped> = block.clone();
        std::thread::spawn(move || block.set(StallsWhenDropped(5, None)))
    };
    landed.notified().await;
    assert_eq!(block.get().0, 5);
    version.set(1);
    lithia::flush().await;
    started.notified().await; // the refreshed block is under way
    resume.open();
    tokio::task::block_in_place(|| writer.join().unwrap());
    deliver.notify_one();
    lithia::testing::settled(&block).await;
    assert!(block.node.state().get() == lithia::State::Ready);
    assert_eq!(block.get().0, 10, "the block's item landed");
}

/// A block that started from one propagation window while the writer check refused it in another is not rerun once the
/// other has settled, and leaves nothing for the next refresh's block, whose writes all land (spec §7.4; §8).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_block_refused_in_one_propagation_window_and_started_from_another_costs_the_next_block_no_write() {
    let written: SourceHandle<u32> = node!(0);
    let step: SourceHandle<u32> = node!(0);
    let hold: SourceHandle<bool> = node!(false);
    let write: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let delivered: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let held: Arc<tokio::sync::Notify> = Arc::new(tokio::sync::Notify::new());
    let resume: Arc<Latch> = Arc::new(Latch::default());
    let _resume_on_exit: OpenOnDrop = OpenOnDrop(resume.clone());
    let blocks: Arc<std::sync::Mutex<Vec<u32>>> = Arc::default();
    let creator: DerivedHandle<Vec<SourceHandle<()>>> = node!(|written, step, hold| {
        let _ = written.get();
        let number: u32 = *step.get();
        let block: SourceHandle<()> = node!(
            async {
                blocks.lock().unwrap().push(*number);
                if *number == 0 {
                    write.notified().await;
                    written.set(1);
                    tokio::task::yield_now().await; // the poll's end delivers the write
                    delivered.notify_one();
                } else if *number == 2 {
                    written.set(7);
                }
            },
            { key: 0u8 },
        );
        if *hold.get() && number == 0 {
            held.notify_one();
            tokio::task::block_in_place(|| resume.wait());
        }
        vec![block]
    });
    lithia::flush().await;
    // One rerun of the creator serves the propagation window of the first block's write, which refuses the refreshed
    // block, and that of the step, which starts it: both supersede a run held meanwhile.
    hold.set(true);
    held.notified().await;
    write.notify_one();
    delivered.notified().await;
    step.set(1);
    tokio::task::yield_now().await; // delivers the step
    resume.open();
    lithia::testing::settled(&creator).await;
    assert_eq!(*blocks.lock().unwrap(), [0, 1], "the refused block ran once");
    step.set(2);
    lithia::testing::settled(&creator).await;
    assert_eq!(*blocks.lock().unwrap(), [0, 1, 2]);
    assert_eq!(*written.get(), 7, "the next block's write landed");
}

/// A value with no `PartialEq`: a reclaimed keyed source node always takes the new one.
struct Opaque(u32);

#[lithia::test]
async fn a_reclaimed_keyed_source_takes_a_new_value_it_cannot_compare() {
    let n: SourceHandle<u32> = node!(1);
    let creator: DerivedHandle<Vec<SourceHandle<Opaque>>> = node!(|n| vec![node!(Opaque(*n.get()), { key: 0u8 })]);
    lithia::flush().await;
    assert_eq!(creator.get()[0].get().0, 1);
    n.set(2);
    lithia::flush().await;
    assert_eq!(creator.get()[0].get().0, 2);
}

/// Masks a crate gives a keyed node are compared when it is looked up, so one whose captures are equal and whose
/// masks change is made anew too, and reads what it is told (spec §7.6, Access; §10.1, Keyed nodes).
#[lithia::test]
async fn a_keyed_node_with_equal_captures_a_crate_gives_other_masks_is_made_anew() {
    use lithia_access::{Options, SubNode};
    let pair: SourceHandle<(u32, u32)> =
        node!((1, 2), { __layer: |o: Options<(u32, u32)>| lithia_access::sub_nodes(o, 2, pair_diff) });
    let use_first: SourceHandle<bool> = node!(true);
    let shown: DerivedHandle<Option<DerivedHandle<u32>>> = node!(|use_first| {
        let at: u8 = if *use_first.get() { 0 } else { 1 };
        Some(node!(
            |pair| pair.get().0 + pair.get().1,
            { key: 0u8, __layer: move |o: Options<u32>| lithia_access::reads(o, &[&[SubNode::part(at)]]) },
        ))
    });
    lithia::flush().await;
    let first: DerivedHandle<u32> = (*shown.get()).clone().expect("shown");
    use_first.set(false);
    lithia::flush().await;
    let second: DerivedHandle<u32> = (*shown.get()).clone().expect("shown");
    assert_ne!(first.id(), second.id(), "the node told to read `.1` is a new one");
    pair.set((1, 5));
    lithia::flush().await;
    assert_eq!(*second.get(), 6, "the node told to read `.1` reruns when it changes");
}

/// Two keyed source nodes of blocks that emit, one its value and one a load of it, made from what a row holds.
#[derive(Clone)]
struct KeyedBlocks {
    there: SourceHandle<u32>,
    awaited: SourceHandle<u32>,
}

/// A keyed block that emits runs in each run of its maker; what it captures decides whether a load it emits starts again
/// (spec §4.7, §10.1).
#[lithia::test]
async fn a_keyed_block_that_emits_loads_again_only_where_its_captures_changed() {
    let row: SourceHandle<(u32, u32)> = node!((1, 0));
    let calls: Arc<AtomicU32> = Arc::default();
    let loads: Arc<AtomicU32> = Arc::default();
    let blocks: DerivedHandle<KeyedBlocks> = node!(
        |row| {
            let captured: u32 = row.get().0;
            let loads: Arc<AtomicU32> = Arc::clone(loads);
            let there: SourceHandle<u32> = node!({ calls.fetch_add(1, Ordering::SeqCst); emit { node: captured * 10 } }, { key: 1u8 });
            let awaited: SourceHandle<u32> =
                node!({ calls.fetch_add(1, Ordering::SeqCst); emit { node: async move { loads.fetch_add(1, Ordering::SeqCst); captured * 100 } } }, { key: 2u8 });
            KeyedBlocks { there, awaited }
        },
        { init: KeyedBlocks { there: node!(0), awaited: node!(0) }, no_equals }
    );
    lithia::testing::settled(&blocks).await;
    let KeyedBlocks { there, awaited }: KeyedBlocks = (*blocks.get()).clone();
    lithia::testing::settled(&awaited).await;
    assert_eq!((*there.get(), *awaited.get(), count(&calls), count(&loads)), (10, 100, 2, 1));
    let live: usize = lithia::testing::live_nodes().await;
    row.set((1, 1));
    lithia::testing::settled(&blocks).await;
    assert_eq!((*there.get(), *awaited.get(), count(&calls), count(&loads)), (10, 100, 4, 1), "nothing loads again");
    row.set((2, 1));
    lithia::testing::settled(&blocks).await;
    lithia::testing::settled(&awaited).await;
    assert_eq!(
        (*there.get(), *awaited.get(), count(&calls), count(&loads)),
        (20, 200, 6, 2),
        "the same nodes, refreshed"
    );
    row.set((2, 2));
    lithia::testing::settled(&blocks).await;
    assert_eq!((count(&calls), count(&loads)), (8, 2), "the refresh's captures are the ones compared now");
    assert_eq!(lithia::testing::live_nodes().await, live);
}

/// A refreshed node keeps the value it has where its new block emits none, shows it while it awaits a load, and awaits no
/// more what the block before handed over (spec §3.6, §10.1).
#[lithia::test]
async fn a_refresh_by_a_block_writes_what_the_block_emits_and_nothing_else() {
    let row: SourceHandle<u32> = node!(1);
    let gate: Arc<tokio::sync::Notify> = Arc::default();
    let made: DerivedHandle<Option<SourceHandle<u32>>> = node!(|row| {
        let captured: u32 = *row.get();
        let gate: Arc<tokio::sync::Notify> = Arc::clone(gate);
        Some(node!(
            {
                match captured {
                    1 => { emit { node: 1 }; }
                    2 => {}
                    3 => { emit { node: async { std::future::pending().await } }; }
                    4 => { emit { node: 40 }; emit { node: async move { gate.notified().await; 41 } }; }
                    _ => { emit { node: 5 }; }
                }
            },
            { key: 0u8, init: 99 },
        ))
    });
    lithia::testing::settled(&made).await;
    let node: SourceHandle<u32> = (*made.get()).clone().expect("made");
    let shows = || (*node.node.state().get(), *node.get());
    assert_eq!(shows(), (lithia::State::Ready, 1));
    for (captured, state, value) in [
        (2, lithia::State::Ready, 1),
        (3, lithia::State::Pending, 1),
        (4, lithia::State::Pending, 40),
        (5, lithia::State::Ready, 5),
        (3, lithia::State::Pending, 5),
        (2, lithia::State::Ready, 5),
        (4, lithia::State::Pending, 40),
    ] {
        row.set(captured);
        lithia_test::until(|| shows() == (state, value)).await;
    }
    gate.notify_one();
    lithia_test::until(|| shows() == (lithia::State::Ready, 41)).await;
}

/// A captured value whose comparison with 1 panics.
#[derive(Clone)]
struct PanicsAtOne(u32);

impl PartialEq for PanicsAtOne {
    fn eq(&self, other: &PanicsAtOne) -> bool {
        assert!(self.0 != 1 && other.0 != 1, "a comparison");
        self.0 == other.0
    }
}

/// A run that panics as it compares what a keyed node captured has taken the node over: that follows its parents still.
#[lithia::test]
async fn a_keyed_node_runs_on_as_the_comparison_of_its_captures_panics() {
    let (tick, version): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(0));
    let made: Arc<std::sync::Mutex<Option<DerivedHandle<u32>>>> = Arc::default();
    let maker: DerivedHandle<()> = node!(|version| {
        let captured: PanicsAtOne = PanicsAtOne(*version.get());
        let child: DerivedHandle<u32> = node!(
            |tick| {
                let _ = &captured;
                *tick.get()
            },
            { key: 0u8 },
        );
        *made.lock().unwrap() = Some(child);
    });
    lithia::flush().await;
    let child: DerivedHandle<u32> = made.lock().unwrap().clone().unwrap();
    version.set(1);
    lithia::flush().await;
    assert!(maker.node.error().get().is_some());
    tick.set(50);
    lithia_test::until(|| *child.get() == 50).await;
}
