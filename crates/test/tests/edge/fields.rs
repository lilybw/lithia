// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The fields of `node!(x: …, y: …)`: each a node of its own, which keeps no other, and the order they are evaluated in
//! (spec §3.7).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use lithia::{DerivedHandle, Metadata, SourceHandle, State, node};
use tokio::sync::Notify;

/// The names given, in order.
type Order = Arc<Mutex<Vec<&'static str>>>;

/// Two sources of one node.
type TwoSources = (SourceHandle<u32>, SourceHandle<u32>);

/// Notes that `name` was evaluated, and gives `value`.
fn noted<T>(order: &Order, name: &'static str, value: T) -> T {
    order.lock().unwrap().push(name);
    value
}

/// `value` once `gate` lets it through.
async fn once(gate: Arc<Notify>, value: u32) -> u32 {
    gate.notified().await;
    value
}

/// How many nodes `make` adds, kept until counted.
async fn nodes_of<Made>(make: impl FnOnce() -> Made) -> usize {
    let base: usize = lithia::testing::live_nodes().await;
    let made: Made = make();
    let nodes: usize = lithia::testing::live_nodes().await - base;
    drop(made);
    nodes
}

/// One node a field, whatever its form, beside that of the whole.
#[lithia::test]
async fn each_field_is_a_node_of_its_own() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    assert_eq!(nodes_of(|| node!(x: 1u32, y: 2u32)).await, 3);
    assert_eq!(nodes_of(|| node!(x: 1u32, y: once(gate.clone(), 2), z: async { 3u32 })).await, 4);
    assert_eq!(nodes_of(|| node!(x: 1u32, y: node!(2u32), double: |x| *x.get() * 2)).await, 4);
    assert_eq!(nodes_of(|| node!(x: 1u32, inner: node!(a: 1u32, b: 2u32))).await, 5);
    // A value that turns out to be a node is that node.
    let there: SourceHandle<u32> = node!(5);
    let same: SourceHandle<u32> = there.clone();
    assert_eq!(nodes_of(|| node!(x: 1u32, y: same)).await, 2);
    let kept = node!(x: 1u32, y: there.clone());
    there.set(6);
    assert_eq!((*kept.x.get(), *kept.y.get()), (1, 6));
}

#[lithia::test]
async fn fields_are_evaluated_in_the_order_written() {
    let order: Order = Order::default();
    let at: Order = order.clone();
    let made = node!(
        a: noted(&at, "a", 1u32),
        b: node!(noted(&at, "b", 2u32)),
        c: node!(d: noted(&at, "c.d", 3u32)),
        e: noted(&at, "e", 5u32),
        f: noted(&at, "f", *a.get() + 10),
        g: noted(&at, "g", 7u32),
    );
    assert_eq!(*order.lock().unwrap(), ["a", "b", "c.d", "e", "f", "g"]);
    assert_eq!((*made.a.get(), *made.b.get(), *made.c.d.get(), *made.e.get()), (1, 2, 3, 5));
    assert_eq!((*made.f.get(), *made.g.get()), (11, 7));
}

/// A name a field reads is what it is where that field is written: a later field is not there yet.
#[lithia::test]
async fn a_field_does_not_see_a_later_one() {
    let limit: SourceHandle<u32> = node!(5);
    let captured = node!(w: 1u32, d: |w| *w.get() + *limit.get(), limit: 100u32);
    let depended = node!(w: 1u32, d: |w, limit| *w.get() + *limit.get(), limit: 100u32);
    let alone = node!(w: 1u32, d: |limit| *limit.get(), limit: 100u32);
    lithia::flush().await;
    assert_eq!((*captured.d.get(), *depended.d.get(), *alone.d.get()), (6, 6, 5));
    limit.set(6);
    lithia::flush().await;
    assert_eq!((*captured.d.get(), *depended.d.get(), *alone.d.get()), (6, 7, 6));
}

/// A derived field takes its captures and evaluates its options where it is written, before a later field's value.
#[lithia::test]
async fn a_derived_field_is_made_before_a_later_value_is_evaluated() {
    let mut n: u32 = 1;
    let counted = node!(
        w: 1u32,
        d: |w| n + *w.get(),
        h: { n += 10; n },
    );
    let order: Order = Order::default();
    let at: Order = order.clone();
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let awaited: Arc<Notify> = gate.clone();
    let options = node!(
        w: 1u32,
        d: node!(async |w| *w.get() + once(awaited.clone(), 1).await, { init: noted(&at, "d", 7) }),
        h: noted(&at, "h", 3u32),
    );
    assert_eq!(*order.lock().unwrap(), ["d", "h"]);
    lithia::flush().await;
    assert_eq!((*counted.d.get(), *counted.h.get()), (2, 11));
    assert_eq!((*options.d.get(), *options.h.get()), (7, 3));
    gate.notify_one();
    lithia::testing::settled(&options.d).await;
    assert_eq!(*options.d.get(), 2);
}

/// A value reads an earlier field where it is written, in a macro's text too, once.
#[lithia::test]
async fn a_value_may_read_an_earlier_field() {
    #[expect(non_snake_case, reason = "a name written like a constant's is a field's like any other")]
    let made = node!(
        x: 1u32,
        shown: format!("{}", *x.get() + 1),
        inline: { let now: u32 = *x.get(); format!("{now}") },
        Upper: 4u32,
        next: *Upper.get() + 1,
        same: x.clone(),
    );
    assert_eq!((made.shown.get().as_str(), made.inline.get().as_str(), *made.next.get()), ("2", "1", 5));
    made.x.set(9);
    lithia::flush().await;
    assert_eq!((made.shown.get().as_str(), *made.same.get()), ("2", 9), "a value is computed once");
}

/// A field written as a `node!` has the options written in it.
#[lithia::test]
async fn a_field_keeps_its_own_options() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let made = node!(
        x: node!(1u32, { no_equals }),
        y: 1u32,
        z: node!(once(gate.clone(), 8), { init: 3 }),
    );
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let (x, y): TwoSources = (made.x.clone(), made.y.clone());
    let seen: Arc<AtomicU32> = runs.clone();
    let _of_x: DerivedHandle<()> = node!(|x| {
        let _ = x.get();
        seen.fetch_add(1, Ordering::SeqCst);
    });
    let seen: Arc<AtomicU32> = runs.clone();
    let _of_y: DerivedHandle<()> = node!(|y| {
        let _ = y.get();
        seen.fetch_add(100, Ordering::SeqCst);
    });
    lithia::flush().await;
    assert_eq!((runs.load(Ordering::SeqCst), *made.z.get(), *made.z.state().get()), (101, 3, State::Pending));
    made.x.set(1);
    made.y.set(1);
    lithia::flush().await;
    assert_eq!(runs.load(Ordering::SeqCst), 102, "x takes every write, y a changed one alone");
    gate.notify_one();
    lithia::testing::settled(&made.z).await;
    assert_eq!(*made.z.get(), 8);
}

/// Options follow a field's value with no comma, whatever its form is; those of the whole come last, after one (spec §3.2).
#[lithia::test]
async fn options_follow_a_fields_value_in_every_form() {
    struct Point {
        x: u32,
    }
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let outer: SourceHandle<u32> = node!(1);
    let made = node!(
        value: 1u32 { no_equals },
        typed: Vec<u32> = Vec::new() { equals: |a: &Vec<u32>, b: &Vec<u32>| a.len() == b.len() },
        called: Vec::<u8>::new() {},
        braced: vec! { 1u32 } { no_equals },
        future: once(gate.clone(), 8) { init: 3 },
        block: async { once(gate.clone(), 9).await } { init: 4 },
        emits: { emit { node: 5u32 } } { no_equals },
        computed: { let two: u32 = 2; two * 3 } { no_equals },
        matched: match *outer.get() { 1 => 7u32, _ => 0 } { no_equals },
        chosen: if *outer.get() == 1 { 8u32 } else { 0 } { no_equals },
        unsafely: unsafe { std::mem::zeroed::<u32>() } { no_equals },
        literal: (Point { x: 6 }).x { no_equals },
        double: |outer| *outer.get() * 2 { init: 11, no_equals },
        half: |outer| { *outer.get() / 2 } { no_equals },
        renamed: |outer| match *outer.get() { 1 => 10u32, _ => 0 } { no_equals },
        both: (one, two) { emit { one: 1u32, two: 2u32 } } { disposed: MASK },
        nested: node!(12u32, { no_equals }),
        { disposed: MASK },
    );
    lithia::flush().await;
    assert_eq!((*made.value.get(), made.typed.get().len(), made.called.get().len()), (1, 0, 0));
    assert_eq!((made.braced.get().as_slice(), *made.future.get(), *made.block.get()), (&[1u32][..], 3, 4));
    assert_eq!((*made.emits.get(), *made.computed.get(), *made.matched.get(), *made.chosen.get()), (5, 6, 7, 8));
    assert_eq!((*made.unsafely.get(), *made.literal.get()), (0, 6));
    assert_eq!((*made.double.get(), *made.half.get(), *made.renamed.get()), (2, 0, 10));
    assert_eq!((*made.both.one.get(), *made.both.two.get(), *made.nested.get()), (1, 2, 12));
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let count: Arc<AtomicU32> = runs.clone();
    let _reader: DerivedHandle<()> = node!(|made.value as value, made.typed as typed| {
        let _ = (*value.get(), typed.get().len());
        count.fetch_add(1, Ordering::SeqCst);
    });
    lithia::flush().await;
    made.typed.set(Vec::new());
    lithia::flush().await;
    assert_eq!(runs.load(Ordering::SeqCst), 1, "its own comparator finds them equal");
    made.value.set(1);
    lithia::flush().await;
    assert_eq!(runs.load(Ordering::SeqCst), 2, "every write of a field with `no_equals` counts");
    gate.notify_waiters();
    lithia::testing::settled(&made.future).await;
    lithia::testing::settled(&made.block).await;
    assert_eq!((*made.future.get(), *made.block.get()), (8, 9));
}

/// A value in parentheses takes options as any other; a list of outputs is one before a body alone (spec §3.2, §3.7).
#[lithia::test]
async fn options_follow_a_fields_value_in_parentheses() {
    #[derive(Clone)]
    struct Point {
        x: u32,
    }
    let count: u32 = 2;
    let outer: SourceHandle<u32> = node!(1);
    let made = node!(
        literal: (Point { x: 1 }) { no_equals },
        sum: (count + 1) { no_equals },
        range: (1u32..4) { no_equals },
        name: (count) { no_equals },
        unit: () { no_equals },
        half: |outer| (*outer.get()) { no_equals },
        host: (count) { emit { count: 5u32 } },
        body: |outer| (low) { emit { low: *outer.get() } } { disposed: MASK },
    );
    lithia::flush().await;
    assert_eq!((made.literal.get().x, *made.sum.get(), (*made.range.get()).clone()), (1, 3, 1..4));
    assert_eq!((*made.name.get(), *made.unit.get(), *made.half.get()), (2, (), 1));
    assert_eq!((*made.host.count.get(), *made.body.low.get()), (5, 1));
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let counted: Arc<AtomicU32> = runs.clone();
    let _reader: DerivedHandle<()> = node!(|made.name as name, made.sum as sum| {
        let _ = (*name.get(), *sum.get());
        counted.fetch_add(1, Ordering::SeqCst);
    });
    lithia::flush().await;
    made.name.set(2);
    lithia::flush().await;
    made.sum.set(3);
    lithia::flush().await;
    assert_eq!(runs.load(Ordering::SeqCst), 3, "every write of a field with `no_equals` counts");
}

/// `disposed` on a field says what that field alone shows once it is disposed of (spec §10.5).
#[lithia::test]
async fn a_fields_disposed_option_is_its_own() {
    let made = node!(kept: 1u32 { disposed: MASK }, failed: 2u32);
    lithia::dispose(&made.kept);
    lithia::dispose(&made.failed);
    assert_eq!((*made.kept.state().get(), *made.kept.get()), (State::Ready, 1));
    assert_eq!(*made.failed.state().get(), State::Ghost);
}

#[lithia::test]
async fn each_field_is_shown_where_its_value_is_written() {
    let made = node!(
        x: 1u32,
        y: 2u32,
    );
    let (x, y): (String, String) = (format!("{:?}", made.x), format!("{:?}", made.y));
    let line = |shown: &str| -> u32 {
        let after: &str = shown.split_once("fields.rs:").expect("names the file").1;
        after.chars().take_while(char::is_ascii_digit).collect::<String>().parse().expect("a line")
    };
    assert_eq!(line(&y), line(&x) + 1, "{x} and {y}");
}

/// `key` on the whole keeps each field, as it keeps each output (spec §4.7).
#[lithia::test]
async fn a_keyed_node_of_fields_is_found_again_and_refreshed_as_one_of_outputs_is() {
    let picked: SourceHandle<u32> = node!(1);
    let rerun: SourceHandle<u32> = node!(0);
    let made: DerivedHandle<Option<(TwoSources, TwoSources)>> = node!(|picked, rerun| {
        let _ = rerun.get();
        let from: u32 = *picked.get();
        let fields = node!(low: from, double: from * 2, { key: 0u8 });
        let outputs = node!((low, double) { emit { low: from, double: from * 2 } }, { key: 0u8 });
        Some(((fields.low.clone(), fields.double.clone()), (outputs.low.clone(), outputs.double.clone())))
    });
    lithia::flush().await;
    let (fields, outputs): (TwoSources, TwoSources) = (*made.get()).clone().expect("made");
    let read = |(low, double): &TwoSources| -> (u32, u32) { (*low.get(), *double.get()) };
    assert_eq!((read(&fields), read(&outputs)), ((1, 2), (1, 2)));
    for (low, _) in [&fields, &outputs] {
        low.set(5);
    }
    rerun.set(1);
    lithia::flush().await;
    assert_eq!((read(&fields), read(&outputs)), ((5, 2), (5, 2)), "the same captures write nothing");
    picked.set(20);
    lithia::flush().await;
    assert_eq!((read(&fields), read(&outputs)), ((20, 40), (20, 40)), "a refresh writes what is emitted");
}

/// A field of a keyed whole whose block would write another node now is a new node, as any keyed node is, and the
/// whole's other fields stay the nodes they are (spec §4.7).
#[lithia::test]
async fn a_new_write_target_of_a_field_of_a_keyed_whole_makes_that_field_a_new_node() {
    let targets: TwoSources = (node!(0), node!(0));
    let to_first: SourceHandle<bool> = node!(true);
    let rerun: SourceHandle<u32> = node!(0);
    let made: DerivedHandle<Option<TwoSources>> = node!(|to_first, rerun| {
        let _ = rerun.get();
        let target: SourceHandle<u32> = if *to_first.get() { targets.0.clone() } else { targets.1.clone() };
        let whole = node!(
            x: 1u32,
            y: async {
                target.set(5);
                2u32
            },
            { key: 0u8 },
        );
        Some((whole.x.clone(), whole.y.clone()))
    });
    lithia::flush().await;
    let ids = || -> (lithia::NodeId, lithia::NodeId) {
        let made: TwoSources = (*made.get()).clone().expect("made");
        (made.0.id(), made.1.id())
    };
    let first: (lithia::NodeId, lithia::NodeId) = ids();
    rerun.set(1);
    lithia::flush().await;
    assert_eq!(ids(), first);
    to_first.set(false);
    lithia::flush().await;
    assert_eq!(ids().0, first.0, "the field that writes nothing stays");
    assert_ne!(ids().1, first.1, "the field that writes another node is a new one");
}

/// Each field held alone keeps no other, nor the node of the whole, which is no parent of theirs (spec §3.7, §10.1).
#[lithia::test]
async fn a_field_held_alone_keeps_nothing_of_the_others() {
    let evaluated: Arc<AtomicU32> = Arc::default();
    let counts: Arc<AtomicU32> = evaluated.clone();
    let make = move || {
        node!(x: 1u32, y: {
            counts.fetch_add(1, Ordering::SeqCst);
            *x.get() + 1
        })
    };
    let base: usize = lithia::testing::live_nodes().await;
    let whole = make();
    assert_eq!(lithia::testing::live_nodes().await, base + 3);
    whole.node.set(());
    lithia::reflow(&whole.node);
    lithia::flush().await;
    let y: SourceHandle<u32> = whole.y.clone();
    drop(whole);
    assert_eq!(lithia::testing::live_nodes().await, base + 1, "`y` alone");
    assert_eq!((*y.get(), *y.state().get()), (2, State::Ready));
    drop(y);
    assert_eq!(lithia::testing::live_nodes().await, base);
    let host: SourceHandle<()> = make().node.handle().clone();
    assert_eq!(lithia::testing::live_nodes().await, base + 1, "the node of the whole alone");
    lithia::dispose(&host);
    lithia::flush().await;
    assert_eq!(evaluated.load(Ordering::SeqCst), 2, "once a whole");
}

/// A reader of `x` goes with the last that could change it, though a body writes `y` still (spec §10.1).
#[lithia::test]
async fn a_body_that_writes_one_field_keeps_no_reader_of_another() {
    let written: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let whole = node!(x: 1u32, y: 2u32);
    let y: SourceHandle<u32> = whole.y.clone();
    node!(|written| y.set(*written.get() + 1));
    node!(|whole.x as part| {
        let _: u32 = *part.get();
    });
    lithia::flush().await;
    drop((whole, y));
    assert_eq!(lithia::testing::live_nodes().await, base + 2, "`y` and the body that writes it");
}

/// `scope` on the node of the whole says nothing of its fields (spec §10.3).
#[lithia::test]
async fn a_scope_on_the_whole_reaches_its_own_node_alone() {
    let trigger: SourceHandle<u32> = node!(0);
    let [of_whole, of_x]: [Arc<AtomicU32>; 2] = Default::default();
    let whole = node!(x: 1u32, y: 2u32);
    whole.node.scope();
    let (seen_by_whole, seen_by_x): (Arc<AtomicU32>, Arc<AtomicU32>) = (of_whole.clone(), of_x.clone());
    node!(|whole, trigger| {
        let _: () = *whole.node.get();
        seen_by_whole.store(*trigger.get(), Ordering::SeqCst);
    });
    node!(|whole.x as part, trigger| seen_by_x.store(*part.get() + *trigger.get(), Ordering::SeqCst));
    lithia::flush().await;
    drop(whole);
    trigger.set(10);
    lithia::flush().await;
    assert_eq!((of_whole.load(Ordering::SeqCst), of_x.load(Ordering::SeqCst)), (0, 11));
}
