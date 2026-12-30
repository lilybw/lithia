// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `node!(x: 1, y: 2)` beside `node!((x, y) { emit { x: 1, y: 2 } })`, which it is short for: whatever is done to the
//! whole or to one part, nobody can tell which of the two was written (spec §3.7).

use std::fmt::Debug;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lithia::node::Changes;
use lithia::{DerivedHandle, Metadata, NodeValue, Ref, SourceHandle, State, node};
use tokio::sync::Notify;

use super::drops::Flags;

/// Gives `value` once `gate` opens.
async fn once(gate: Arc<Notify>, value: u32) -> u32 {
    gate.notified().await;
    value
}

/// Fails once `gate` opens.
async fn fails(gate: Arc<Notify>) -> u32 {
    gate.notified().await;
    panic!("no answer")
}

/// The state and error of `node`, and whether it refuses a read.
fn condition<N: Metadata>(node: &N) -> String {
    let error: String = match &*node.error().get() {
        Some(error) => format!("{error}"),
        None => String::from("no error"),
    };
    format!("{:?}, {error}", *node.state().get())
}

/// What `stream` has at once.
async fn waiting<K: NodeValue + Debug>(stream: &mut Changes<K>) -> String {
    match tokio::time::timeout(Duration::from_millis(20), stream.next()).await {
        Ok(Some(value)) => format!("{:?}", value.as_ref()),
        Ok(None) => String::from("ended"),
        Err(_) => String::from("nothing"),
    }
}

/// What was seen, one line each, with the ids of nodes numbered as they first appear.
#[derive(Default)]
struct Seen {
    lines: Vec<String>,
}

impl Seen {
    fn note(&mut self, what: &str, seen: impl Debug) {
        self.lines.push(format!("{what}: {}", without_places(&without_ids(&format!("{seen:?}")))));
    }
}

fn without_ids(text: &str) -> String {
    let mut parts: std::str::Split<'_, &str> = text.split("NodeId(");
    let mut out: String = parts.next().unwrap_or_default().to_string();
    let mut known: Vec<&str> = Vec::new();
    for part in parts {
        let (id, rest): (&str, &str) = part.split_once(')').unwrap_or((part, ""));
        let at: usize = known.iter().position(|other: &&str| *other == id).unwrap_or_else(|| {
            known.push(id);
            known.len() - 1
        });
        out.push_str(&format!("NodeId(#{at}){rest}"));
    }
    out
}

/// `text` without the numbers that follow each `mark`, such as the line and the column of a node's site.
fn without_numbers_after(text: &str, mark: &str) -> String {
    fn is_number(each: char) -> bool {
        each.is_ascii_digit() || each == ':'
    }
    let pieces: Vec<&str> = text.split(mark).collect();
    let first: &str = pieces.first().copied().unwrap_or_default();
    let rest: Vec<String> =
        pieces.iter().skip(1).map(|piece: &&str| format!("{mark}{}", piece.trim_start_matches(is_number))).collect();
    std::iter::once(first.to_string()).chain(rest).collect()
}

/// `text` without where a node is written: its site's place, and its ordinal among the function's nodes.
fn without_places(text: &str) -> String {
    ["two_forms.rs:", "ByNobodyNode", "ExplicitOneNode", "NodeL"]
        .into_iter()
        .fold(text.to_string(), |text: String, mark: &str| without_numbers_after(&text, mark))
}

/// An effect's count of its runs.
macro_rules! readers {
    ($whole:ident, $of_whole:ident, $of_x:ident, $of_y:ident, $of_both:ident, $runs:ident) => {
        let [$of_whole, $of_x, $of_y, $of_both]: [Arc<AtomicU32>; 4] = Default::default();
        let (w, x, y, both): (Arc<AtomicU32>, Arc<AtomicU32>, Arc<AtomicU32>, Arc<AtomicU32>) =
            ($of_whole.clone(), $of_x.clone(), $of_y.clone(), $of_both.clone());
        let _w: DerivedHandle<()> = node!(|$whole| {
            let _: () = *$whole.node.get();
            w.fetch_add(1, Ordering::SeqCst);
        });
        let _x: DerivedHandle<()> = node!(|$whole.x as part| {
            let _: u32 = *part.get();
            x.fetch_add(1, Ordering::SeqCst);
        });
        let _y: DerivedHandle<()> = node!(|$whole.y as part| {
            let _: u32 = *part.get();
            y.fetch_add(1, Ordering::SeqCst);
        });
        let _both: DerivedHandle<()> = node!(|$whole.x as one, $whole.y as other| {
            let _: u32 = *one.get() + *other.get();
            both.fetch_add(1, Ordering::SeqCst);
        });
        lithia::flush().await;
        // What each reader ran since it was asked last.
        let $runs = || -> [u32; 4] {
            [$of_whole.swap(0, Ordering::SeqCst), $of_x.swap(0, Ordering::SeqCst), $of_y.swap(0, Ordering::SeqCst), $of_both.swap(0, Ordering::SeqCst)]
        };
        let _: [u32; 4] = $runs();
    };
}

/// All that is seen of the forms `$plain`, whose values are there, `$awaited`, whose `y` a load gives, `$failing`, whose
/// `y` fails, and `$flags`, whose values say when they drop.
macro_rules! observed {
    ($plain:expr, $awaited:expr, $failing:expr, $flags:expr) => {{
        let mut seen: Seen = Seen::default();
        let (plain, awaited, failing, flags) = ($plain, $awaited, $failing, $flags);

        // Dispose of the whole.
        {
            let whole = plain();
            readers!(whole, of_whole, of_x, of_y, of_both, runs);
            lithia::dispose(&whole);
            lithia::flush().await;
            seen.note("dispose(whole), runs", runs());
            seen.note("dispose(whole), whole", condition(&whole));
            seen.note("dispose(whole), x", condition(&whole.x));
            seen.note("dispose(whole), whole.try_set", whole.node.try_set(()).is_ok());
            seen.note("dispose(whole), x.try_set", whole.x.try_set(5).is_ok());
            lithia::flush().await;
            seen.note("dispose(whole), x set, runs", runs());
            seen.note("dispose(whole), values", (*whole.x.get(), *whole.y.get()));
        }
        // Dispose of one part.
        {
            let whole = plain();
            readers!(whole, of_whole, of_x, of_y, of_both, runs);
            lithia::dispose(&whole.x);
            lithia::flush().await;
            seen.note("dispose(x), runs", runs());
            seen.note("dispose(x), whole", condition(&whole));
            seen.note("dispose(x), x", condition(&whole.x));
            seen.note("dispose(x), whole.try_set", whole.node.try_set(()).is_ok());
            seen.note("dispose(x), y.try_set", whole.y.try_set(5).is_ok());
            lithia::flush().await;
            seen.note("dispose(x), y set, runs", runs());
        }
        // Reflow, writes.
        {
            let whole = plain();
            readers!(whole, of_whole, of_x, of_y, of_both, runs);
            lithia::reflow(&whole);
            lithia::flush().await;
            seen.note("reflow(whole), runs", runs());
            lithia::reflow(&whole.x);
            lithia::flush().await;
            seen.note("reflow(x), runs", runs());
            whole.x.set(7);
            lithia::flush().await;
            seen.note("x.set, runs", runs());
            whole.x.set(7);
            lithia::flush().await;
            seen.note("x.set to the same, runs", runs());
            whole.node.set(());
            lithia::flush().await;
            seen.note("whole.set, runs", runs());
            // Two parts written by one body.
            let trigger: SourceHandle<bool> = node!(false);
            let writer: DerivedHandle<()> = {
                let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = (whole.x.clone(), whole.y.clone());
                node!(|trigger| {
                    if *trigger.get() {
                        x.set(20);
                        y.set(21);
                    }
                })
            };
            trigger.set(true);
            lithia::testing::settled(&writer).await;
            lithia::flush().await;
            seen.note("x.set and y.set in a body, runs", runs());
            let gate: Arc<Notify> = Arc::default();
            whole.x.load(once(gate.clone(), 9));
            lithia::flush().await;
            seen.note("x.load, whole", condition(&whole));
            seen.note("x.load, x", condition(&whole.x));
            seen.note("x.load, y", condition(&whole.y));
            gate.notify_one();
            lithia::testing::settled(&whole.x).await;
            lithia::flush().await;
            seen.note("x.load landed, runs", runs());
        }
        // An awaited part, from the start until it lands.
        {
            let gate: Arc<Notify> = Arc::default();
            let whole = awaited(gate.clone());
            seen.note("y awaited, whole at once", condition(&whole));
            seen.note("y awaited, x at once", condition(&whole.x));
            seen.note("y awaited, y at once", condition(&whole.y));
            readers!(whole, of_whole, of_x, of_y, of_both, runs);
            seen.note("y awaited, whole", condition(&whole));
            seen.note("y awaited, values", (*whole.x.get(), *whole.y.get()));
            let settles: bool =
                tokio::time::timeout(Duration::from_millis(20), lithia::testing::settled(&whole)).await.is_ok();
            seen.note("y awaited, the whole is settled", settles);
            gate.notify_one();
            lithia::testing::settled(&whole.y).await;
            lithia::flush().await;
            seen.note("y landed, runs", runs());
            seen.note("y landed, whole", condition(&whole));
            seen.note("y landed, values", (*whole.x.get(), *whole.y.get()));
        }
        // An awaited part, and a write or a dispose before it lands.
        {
            let gate: Arc<Notify> = Arc::default();
            let whole = awaited(gate.clone());
            whole.x.set(5);
            lithia::flush().await;
            seen.note("y awaited, x.set, y", condition(&whole.y));
            whole.node.set(());
            lithia::flush().await;
            seen.note("y awaited, whole.set, y", condition(&whole.y));
            gate.notify_one();
            lithia::testing::settled(&whole.y).await;
            seen.note("y awaited, whole.set, landed", *whole.y.get());
        }
        {
            let gate: Arc<Notify> = Arc::default();
            let whole = awaited(gate.clone());
            lithia::reflow(&whole);
            lithia::flush().await;
            seen.note("y awaited, reflow(whole), y", condition(&whole.y));
            whole.y.set(5);
            lithia::flush().await;
            seen.note("y awaited, y.set, y", condition(&whole.y));
            gate.notify_one();
            lithia::flush().await;
            seen.note("y awaited, y.set, value", *whole.y.get());
        }
        {
            let gate: Arc<Notify> = Arc::default();
            let whole = awaited(gate.clone());
            lithia::flush().await;
            lithia::dispose(&whole);
            lithia::flush().await;
            seen.note("y awaited, dispose(whole), y", condition(&whole.y));
            gate.notify_one();
            lithia::testing::settled(&whole.y).await;
            seen.note("y awaited, dispose(whole), landed", *whole.y.get());
        }
        {
            let gate: Arc<Notify> = Arc::default();
            let whole = awaited(gate.clone());
            lithia::dispose(&whole.y);
            lithia::flush().await;
            seen.note("y awaited, dispose(y), whole", condition(&whole));
            seen.note("y awaited, dispose(y), y", condition(&whole.y));
        }
        // A part that fails.
        {
            let gate: Arc<Notify> = Arc::default();
            let whole = failing(gate.clone());
            readers!(whole, of_whole, of_x, of_y, of_both, runs);
            gate.notify_one();
            lithia_test::until(|| *whole.y.node.state().get() != State::Pending).await;
            lithia::flush().await;
            seen.note("y failed, runs", runs());
            seen.note("y failed, whole", condition(&whole));
            seen.note("y failed, x", condition(&whole.x));
            seen.note("y failed, y", condition(&whole.y).replace(char::is_numeric, "_"));
            seen.note("y failed, x.try_set", whole.x.try_set(3).is_ok());
            whole.y.set(4);
            lithia::flush().await;
            seen.note("y failed, y.set, y", condition(&whole.y));
        }
        // What one part held keeps.
        {
            let dropped: [Arc<AtomicBool>; 2] = Default::default();
            let whole = flags(dropped[0].clone(), dropped[1].clone());
            let x: SourceHandle<Flags> = whole.x.clone();
            drop(whole);
            let _: usize = lithia::testing::live_nodes().await;
            let state = || -> [bool; 2] { [dropped[0].load(Ordering::SeqCst), dropped[1].load(Ordering::SeqCst)] };
            seen.note("x held alone, dropped", state());
            drop(x);
            let _: usize = lithia::testing::live_nodes().await;
            seen.note("nothing held, dropped", state());
        }
        // What a body that writes one part keeps of a reader of another.
        {
            let other: SourceHandle<u32> = node!(0);
            let base: usize = lithia::testing::live_nodes().await;
            let whole = plain();
            node!(|other| whole.y.set(*other.get() + 1));
            node!(|whole.x as part| {
                let _: u32 = *part.get();
            });
            lithia::flush().await;
            let all: usize = lithia::testing::live_nodes().await - base;
            drop(whole);
            seen.note("y written by a body, x read, nodes left", all - (lithia::testing::live_nodes().await - base));
            drop(other);
            seen.note("nothing writes, nodes left", lithia::testing::live_nodes().await < base);
        }
        {
            let gate: Arc<Notify> = Arc::default();
            let whole = awaited(gate.clone());
            let last: Arc<AtomicU32> = Arc::default();
            let reads: Arc<AtomicU32> = last.clone();
            let reader: DerivedHandle<()> = node!(|whole.y| reads.store(*whole.y.get(), Ordering::SeqCst));
            drop(whole);
            lithia::flush().await;
            gate.notify_one();
            lithia_test::until(|| last.load(Ordering::SeqCst) == 7).await;
            seen.note("whole dropped, y read, landed", condition(&reader));
        }
        // A scope on the whole.
        for held in [false, true] {
            let whole = plain();
            whole.node.scope();
            let trigger: SourceHandle<u32> = node!(0);
            let [of_whole, of_x]: [Arc<AtomicU32>; 2] = Default::default();
            {
                let (w, x): (Arc<AtomicU32>, Arc<AtomicU32>) = (of_whole.clone(), of_x.clone());
                let _ = node!(|whole, trigger| {
                    let _: () = *whole.node.get();
                    w.store(*trigger.get(), Ordering::SeqCst);
                });
                let _ = node!(|whole.x as part, trigger| x.store(*part.get() + *trigger.get(), Ordering::SeqCst));
            }
            lithia::flush().await;
            let x: Option<SourceHandle<u32>> = held.then(|| whole.x.clone());
            drop(whole);
            let _: usize = lithia::testing::live_nodes().await;
            trigger.set(10);
            lithia::flush().await;
            seen.note(
                &format!("whole scoped and dropped, x held {held}, readers of whole and x"),
                (of_whole.load(Ordering::SeqCst), of_x.load(Ordering::SeqCst)),
            );
            drop(x);
        }
        // Streams.
        {
            let whole = plain();
            let (mut of_whole, mut of_x, mut of_y): (Changes<()>, Changes<u32>, Changes<u32>) =
                (whole.node.changes(), whole.x.changes(), whole.y.changes());
            seen.note("changes, first", (waiting(&mut of_whole).await, waiting(&mut of_x).await, waiting(&mut of_y).await));
            whole.x.set(8);
            lithia::flush().await;
            seen.note("changes, x.set", (waiting(&mut of_whole).await, waiting(&mut of_x).await, waiting(&mut of_y).await));
            whole.node.set(());
            lithia::flush().await;
            seen.note("changes, whole.set", (waiting(&mut of_whole).await, waiting(&mut of_x).await, waiting(&mut of_y).await));
            lithia::reflow(&whole);
            lithia::flush().await;
            seen.note("changes, reflow", (waiting(&mut of_whole).await, waiting(&mut of_x).await, waiting(&mut of_y).await));
            lithia::dispose(&whole);
            lithia::flush().await;
            seen.note("changes, dispose(whole)", (waiting(&mut of_whole).await, waiting(&mut of_x).await, waiting(&mut of_y).await));
        }
        // How they print.
        {
            let gate: Arc<Notify> = Arc::default();
            for whole in [plain()] {
                seen.note("Debug of the whole", format!("{whole:?}"));
                seen.note("Debug of the whole's node", format!("{:?}", whole.node.handle()));
                seen.note("Debug of x", format!("{:?}", whole.x));
                seen.note("Display of x", format!("{}", whole.x));
                seen.note("names", whole.node.subtle_names());
            }
            let whole = awaited(gate);
            seen.note("y awaited, Debug of the whole", format!("{whole:?}"));
            seen.note("y awaited, Debug of y", format!("{:?}", whole.y));
            seen.note("y awaited, Display of y", format!("{}", whole.y));
            lithia::dispose(&whole);
            seen.note("disposed, Debug of the whole", format!("{whole:?}"));
            seen.note("disposed, Debug of y", format!("{:?}", whole.y));
        }
        // Made in a body: replaced as it reruns.
        {
            let base: usize = lithia::testing::live_nodes().await;
            let again: SourceHandle<u32> = node!(0);
            let made: Arc<Mutex<Vec<SourceHandle<u32>>>> = Arc::default();
            let maker: DerivedHandle<u32> = {
                let (made, plain) = (made.clone(), plain);
                node!(|again| {
                    let whole = plain();
                    made.lock().unwrap().push(whole.x.clone());
                    *again.get() + *whole.y.get()
                })
            };
            lithia::testing::settled(&maker).await;
            again.set(1);
            lithia::flush().await;
            lithia::testing::settled(&maker).await;
            let states: Vec<String> =
                made.lock().unwrap().iter().map(|x: &SourceHandle<u32>| condition(&x)).collect();
            seen.note("made by a body that reran, x", states);
            made.lock().unwrap().clear();
            let _ = base;
        }
        seen
    }};
}

/// The lines of `short` and `explicit` that differ.
fn told_apart(short: Seen, explicit: Seen) -> Vec<(String, String)> {
    assert_eq!(short.lines.len(), explicit.lines.len());
    short
        .lines
        .into_iter()
        .zip(explicit.lines)
        .filter(|(short, explicit): &(String, String)| short != explicit)
        .collect()
}

#[lithia::test]
async fn the_short_form_and_the_explicit_one_are_told_apart_by_nobody() {
    let short: Seen = observed!(
        || node!(x: 1u32, y: 2u32),
        |gate: Arc<Notify>| node!(x: 1u32, y: once(gate, 7)),
        |gate: Arc<Notify>| node!(x: 1u32, y: fails(gate)),
        |one: Arc<AtomicBool>, other: Arc<AtomicBool>| node!(x: Flags(one), y: Flags(other))
    );
    let explicit: Seen = observed!(
        || node!((x, y) { emit { x: 1u32, y: 2u32 } }),
        |gate: Arc<Notify>| node!((x, y) { emit { x: 1u32, y: once(gate, 7) } }),
        |gate: Arc<Notify>| node!((x, y) { emit { x: 1u32, y: fails(gate) } }),
        |one: Arc<AtomicBool>, other: Arc<AtomicBool>| node!((x, y) { emit { x: Flags(one), y: Flags(other) } })
    );
    let differ: Vec<(String, String)> = told_apart(short, explicit);
    assert!(differ.is_empty(), "told apart, the short form first: {differ:#?}");
}

/// Options after a field's value are those after the output's name in the explicit form.
#[lithia::test]
async fn options_say_the_same_in_the_short_form_and_the_explicit_one() {
    let short: Seen = observed!(
        || node!(x: 1u32 { no_equals }, y: 2u32 { disposed: MASK }, { disposed: PEND }),
        |gate: Arc<Notify>| node!(x: 1u32 { disposed: PEND }, y: once(gate, 7) { init: 3 }),
        |gate: Arc<Notify>| node!(x: 1u32 { no_equals }, y: fails(gate) { disposed: MASK }),
        |one: Arc<AtomicBool>, other: Arc<AtomicBool>| node!(x: Flags(one) { no_equals }, y: Flags(other))
    );
    let explicit: Seen = observed!(
        || node!((x { no_equals }, y { disposed: MASK }) { emit { x: 1u32, y: 2u32 } }, { disposed: PEND }),
        |gate: Arc<Notify>| node!((x { disposed: PEND }, y { init: 3 }) { emit { x: 1u32, y: once(gate, 7) } }),
        |gate: Arc<Notify>| node!((x { no_equals }, y { disposed: MASK }) { emit { x: 1u32, y: fails(gate) } }),
        |one: Arc<AtomicBool>, other: Arc<AtomicBool>| node!((x { no_equals }, y) { emit { x: Flags(one), y: Flags(other) } })
    );
    let differ: Vec<(String, String)> = told_apart(short, explicit);
    assert!(differ.is_empty(), "told apart, the short form first: {differ:#?}");
}

/// `x` and `y` with the options `$there`, and with `$awaited` where a load gives `y`, seen in the form `$written`.
macro_rules! with_options {
    (short, { $($there:tt)* }, { $($awaited:tt)* }) => {
        observed!(
            || node!(x: 1u32 { $($there)* }, y: 2u32 { $($there)* }),
            |gate: Arc<Notify>| node!(x: 1u32 { $($there)* }, y: once(gate, 7) { $($awaited)* }),
            |gate: Arc<Notify>| node!(x: 1u32 { $($there)* }, y: fails(gate) { $($awaited)* }),
            |one: Arc<AtomicBool>, other: Arc<AtomicBool>| node!(x: Flags(one), y: Flags(other))
        )
    };
    (explicit, { $($there:tt)* }, { $($awaited:tt)* }) => {
        observed!(
            || node!((x { $($there)* }, y { $($there)* }) { emit { x: 1u32, y: 2u32 } }),
            |gate: Arc<Notify>| node!((x { $($there)* }, y { $($awaited)* }) { emit { x: 1u32, y: once(gate, 7) } }),
            |gate: Arc<Notify>| node!((x { $($there)* }, y { $($awaited)* }) { emit { x: 1u32, y: fails(gate) } }),
            |one: Arc<AtomicBool>, other: Arc<AtomicBool>| node!((x, y) { emit { x: Flags(one), y: Flags(other) } })
        )
    };
}

/// Asserts that a field takes the options in braces, those of a value that is there and those of an awaited one, as the
/// output it is short for does.
macro_rules! a_field_takes {
    ($there:tt, $awaited:tt) => {{
        let short: Seen = with_options!(short, $there, $awaited);
        let explicit: Seen = with_options!(explicit, $there, $awaited);
        let differ: Vec<(String, String)> = told_apart(short, explicit);
        assert!(differ.is_empty(), "{} told apart, the short form first: {differ:#?}", stringify!($awaited));
    }};
}

/// Whether two numbers are both even or both odd.
fn same_parity(one: &u32, other: &u32) -> bool {
    one % 2 == other % 2
}

/// A field is the output it is short for, so it takes each of an output's options, a plain value's too (spec §3.7).
#[lithia::test]
async fn a_field_takes_equals_as_its_output_does() {
    a_field_takes!({ equals: same_parity }, { equals: same_parity });
}

/// `no_equals` is one of them.
#[lithia::test]
async fn a_field_takes_no_equals_as_its_output_does() {
    a_field_takes!({ no_equals }, { no_equals });
}

/// `init` is for a value that is awaited.
#[lithia::test]
async fn a_field_takes_init_as_its_output_does() {
    a_field_takes!({}, { init: 3 });
}

/// A field fails with its store only where its own `resilience` says so, as an output with its host-node (spec §9.2).
#[lithia::test]
async fn a_field_without_resilience_fails_as_its_output_does() {
    a_field_takes!({ resilience: NONE }, { resilience: NONE });
}

/// The same under `PARTIAL`.
#[lithia::test]
async fn a_field_of_partial_resilience_fails_as_its_output_does() {
    a_field_takes!({ resilience: PARTIAL }, { resilience: PARTIAL, init: 3 });
}

/// The same under `COMPLETE`, the default.
#[lithia::test]
async fn a_field_of_complete_resilience_stays_as_its_output_does() {
    a_field_takes!({ resilience: COMPLETE }, { resilience: COMPLETE });
}

/// A disposed field shows what its own `disposed` says, as an output does (spec §10.5).
#[lithia::test]
async fn a_field_disposed_under_mask_shows_what_its_output_does() {
    a_field_takes!({ disposed: MASK }, { disposed: MASK });
}

/// The same under `PEND`.
#[lithia::test]
async fn a_field_disposed_under_pend_shows_what_its_output_does() {
    a_field_takes!({ disposed: PEND }, { disposed: PEND, init: 3 });
}

/// All that is seen of the forms `$plain`, whose values are there, and `$awaited`, whose `y` a load gives, as the whole
/// fails, recovers and is disposed of.
macro_rules! observed_failures {
    ($plain:expr, $awaited:expr) => {{
        let mut seen: Seen = Seen::default();
        let (plain, awaited) = ($plain, $awaited);

        // Dispose of the whole.
        {
            let whole = plain();
            readers!(whole, of_whole, of_x, of_y, of_both, runs);
            let mut states: Changes<State> = lithia::Readable::changes(&whole.y.state());
            seen.note("dispose(whole), y's states before", waiting(&mut states).await);
            lithia::dispose(&whole.node);
            lithia::flush().await;
            seen.note("dispose(whole), y's states", waiting(&mut states).await);
            seen.note("dispose(whole), runs", runs());
            seen.note("dispose(whole), x", condition(&whole.x));
            seen.note("dispose(whole), y", condition(&whole.y));
            whole.y.set(5);
            lithia::flush().await;
            seen.note("dispose(whole), y.set, runs", runs());
            seen.note("dispose(whole), y.set, y", condition(&whole.y));
            seen.note("dispose(whole), values", (*whole.x.get(), *whole.y.get()));
        }
        // A load of the whole that fails, writes of the parts, and the write that ends the failure.
        {
            let gate: Arc<Notify> = Arc::default();
            let whole = plain();
            readers!(whole, of_whole, of_x, of_y, of_both, runs);
            let failing: Arc<Notify> = gate.clone();
            whole.node.load(async move {
                let _: u32 = fails(failing).await;
            });
            lithia::flush().await;
            seen.note("whole awaited, y", condition(&whole.y));
            gate.notify_one();
            lithia_test::until(|| *whole.node.state().get() == State::Failed).await;
            lithia::flush().await;
            seen.note("whole failed, runs", runs());
            seen.note("whole failed, x", condition(&whole.x).replace(char::is_numeric, "_"));
            seen.note("whole failed, y", condition(&whole.y).replace(char::is_numeric, "_"));
            whole.y.set(5);
            lithia::flush().await;
            seen.note("whole failed, y.set, runs", runs());
            seen.note("whole failed, y.set, y", condition(&whole.y).replace(char::is_numeric, "_"));
            whole.node.set(());
            lithia::flush().await;
            seen.note("whole recovered, runs", runs());
            seen.note("whole recovered, x", condition(&whole.x));
            seen.note("whole recovered, y", condition(&whole.y));
            seen.note("whole recovered, values", (*whole.x.get(), *whole.y.get()));
        }
        // The same beside a part that is awaited, whose load lands meanwhile.
        {
            let (gate, of_y_gate): (Arc<Notify>, Arc<Notify>) = Default::default();
            let whole = awaited(of_y_gate.clone());
            readers!(whole, of_whole, of_x, of_y, of_both, runs);
            let failing: Arc<Notify> = gate.clone();
            whole.node.load(async move {
                let _: u32 = fails(failing).await;
            });
            gate.notify_one();
            lithia_test::until(|| *whole.node.state().get() == State::Failed).await;
            lithia::flush().await;
            seen.note("y awaited, whole failed, y", condition(&whole.y).replace(char::is_numeric, "_"));
            of_y_gate.notify_one();
            // Its value may be read a moment before its state tells of it.
            lithia_test::until(|| *whole.y.get() == 7 && *whole.y.state().get() != State::Pending).await;
            lithia::flush().await;
            seen.note("y landed, whole failed, y", condition(&whole.y).replace(char::is_numeric, "_"));
            whole.node.set(());
            lithia::flush().await;
            seen.note("y landed, whole recovered, y", condition(&whole.y));
        }
        // A part disposed of before.
        {
            let whole = plain();
            lithia::dispose(&whole.y);
            lithia::flush().await;
            lithia::dispose(&whole.node);
            lithia::flush().await;
            seen.note("dispose(y), dispose(whole), y", condition(&whole.y));
        }
        seen
    }};
}

/// Asserts that fields which are nodes of their own fail and recover as the outputs they are short for do, with the
/// `resilience` in brackets: those of a store with a key, or a field that names an earlier one.
macro_rules! fails_as_outputs_do {
    (keyed, [$($resilience:tt)*]) => {
        fails_as_outputs_do!(
            [$($resilience)*],
            || node!(x: 1u32 { $($resilience)* }, y: 2u32 { $($resilience)* }, { key: 0u8 }),
            |gate: Arc<Notify>| node!(
                x: 1u32 { $($resilience)* },
                y: once(gate, 7) { init: 0, $($resilience)* },
                { key: 0u8 }
            )
        )
    };
    (after_another, [$($resilience:tt)*]) => {
        fails_as_outputs_do!(
            [$($resilience)*],
            || node!(x: 1u32 { $($resilience)* }, y: *x.get() + 1 { $($resilience)* }),
            |gate: Arc<Notify>| node!(
                x: 1u32 { $($resilience)* },
                y: once(gate, *x.get() + 6) { init: 0, $($resilience)* }
            )
        )
    };
    ([$($resilience:tt)*], $plain:expr, $awaited:expr) => {{
        let explicit: Seen = observed_failures!(
            || node!((x { $($resilience)* }, y { $($resilience)* }) { emit { x: 1u32, y: 2u32 } }),
            |gate: Arc<Notify>| node!((x { $($resilience)* }, y { init: 0, $($resilience)* }) {
                emit { x: 1u32, y: once(gate, 7) }
            })
        );
        let short: Seen = observed_failures!($plain, $awaited);
        let differ: Vec<(String, String)> = told_apart(short, explicit);
        assert!(differ.is_empty(), "told apart, the short form first: {differ:#?}");
    }};
}

/// The `resilience` of a field works wherever its record lies: beside its store's, as where the store has a key (spec
/// §3.7, §9.2).
#[lithia::test]
async fn a_field_of_a_store_with_a_key_fails_as_its_output_does() {
    fails_as_outputs_do!(keyed, [resilience: NONE]);
}

/// The same under `PARTIAL`.
#[lithia::test]
async fn a_field_of_partial_resilience_and_a_key_fails_as_its_output_does() {
    fails_as_outputs_do!(keyed, [resilience: PARTIAL]);
}

/// The same under `COMPLETE`: it goes on.
#[lithia::test]
async fn a_field_of_complete_resilience_and_a_key_stays_as_its_output_does() {
    fails_as_outputs_do!(keyed, [resilience: COMPLETE]);
}

/// And where a field names an earlier one.
#[lithia::test]
async fn a_field_that_names_an_earlier_one_fails_as_its_output_does() {
    fails_as_outputs_do!(after_another, [resilience: NONE]);
}

/// The same under `PARTIAL`.
#[lithia::test]
async fn a_field_of_partial_resilience_that_names_an_earlier_one_fails_as_its_output_does() {
    fails_as_outputs_do!(after_another, [resilience: PARTIAL]);
}

/// The same under `COMPLETE`: it goes on.
#[lithia::test]
async fn a_field_of_complete_resilience_that_names_an_earlier_one_stays_as_its_output_does() {
    fails_as_outputs_do!(after_another, [resilience: COMPLETE]);
}

/// What the two sources a maker makes hold through its reruns and a write from outside, and which of them are kept.
macro_rules! kept_by {
    ($make:expr) => {{
        let make = $make;
        let (n, again): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(0));
        let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|n, again| {
            let _ = again.get();
            make(*n.get())
        });
        lithia::flush().await;
        let first: Ref<Vec<SourceHandle<u32>>> = maker.get();
        let mut seen: Vec<(u32, u32, bool, bool)> = Vec::new();
        for step in 0..4u32 {
            match step {
                0 => first[0].set(9),
                1 | 2 => again.set(step),
                _ => n.set(5),
            }
            lithia::flush().await;
            let now: Ref<Vec<SourceHandle<u32>>> = maker.get();
            let kept = |a: &SourceHandle<u32>, b: &SourceHandle<u32>| -> bool { a.id() == b.id() };
            seen.push((*now[0].get(), *now[1].get(), kept(&first[0], &now[0]), kept(&first[1], &now[1])));
        }
        seen
    }};
}

/// A key on the whole or on one field keeps the same nodes, with the same values, in either form (spec §10.1).
#[lithia::test]
async fn keys_say_the_same_in_the_short_form_and_the_explicit_one() {
    let whole_short: Vec<(u32, u32, bool, bool)> = kept_by!(|given: u32| {
        let store = node!(x: given, y: 2u32, { key: 0u8 });
        vec![store.x.clone(), store.y.clone()]
    });
    let whole_explicit: Vec<(u32, u32, bool, bool)> = kept_by!(|given: u32| {
        let store = node!((x, y) { emit { x: given, y: 2u32 } }, { key: 0u8 });
        vec![store.x.clone(), store.y.clone()]
    });
    assert_eq!(whole_short, [(9, 2, true, true), (9, 2, true, true), (9, 2, true, true), (5, 2, true, true)]);
    assert_eq!(whole_explicit, whole_short);
    let field_short: Vec<(u32, u32, bool, bool)> = kept_by!(|given: u32| {
        let store = node!(x: given { key: 0u8 }, y: 2u32);
        vec![store.x.clone(), store.y.clone()]
    });
    let field_explicit: Vec<(u32, u32, bool, bool)> = kept_by!(|given: u32| {
        let store = node!(x: node!(given, { key: 0u8 }), y: node!(2u32));
        vec![store.x.clone(), store.y.clone()]
    });
    assert_eq!(field_short, [(9, 2, true, true), (9, 2, true, false), (9, 2, true, false), (5, 2, true, false)]);
    assert_eq!(field_explicit, field_short);
}
