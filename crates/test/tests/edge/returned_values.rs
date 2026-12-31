// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a body returns is its node's value as an emit of it would be: a name's function is called, and a future is
//! awaited in an async body and beside a written type too, unless it is of that type (spec §3.1, §3.6).

use std::future::{Future, IntoFuture, Ready, ready};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedHandle, SourceHandle, State, node};
use tokio::sync::Notify;

fn seven() -> u32 {
    7
}

async fn load() -> u32 {
    11
}

async fn load_double(value: u32) -> Option<u32> {
    value.checked_mul(2)
}

async fn load_named(id: u32) -> String {
    format!("user-{id}")
}

#[lithia::test]
async fn a_closure_of_a_name_calls_the_function() {
    let calls: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let counted = {
        let calls: Arc<AtomicU32> = Arc::clone(&calls);
        move || -> u32 { calls.fetch_add(1, Ordering::SeqCst) }
    };
    let n: SourceHandle<u32> = node!(1);
    let called: DerivedHandle<u32> = node!(|n| seven);
    let awaited: DerivedHandle<u32> = node!(|n| load);
    let closure: DerivedHandle<u32> = node!(|n| counted);
    let marked: DerivedHandle<u32> = node!(async |n| load);
    let constant: DerivedHandle<u32> = node!(|n| u32::MAX);
    lithia::testing::settled(&awaited).await;
    lithia::testing::settled(&marked).await;
    lithia::flush().await;
    assert_eq!((*called.get(), *awaited.get(), *marked.get()), (7, 11, 11));
    assert_eq!(*constant.get(), u32::MAX, "a constant is a value");
    assert_eq!(*closure.get(), 0);
    n.set(2);
    lithia::flush().await;
    assert_eq!((*closure.get(), calls.load(Ordering::SeqCst)), (1, 2), "each run calls it");
}

#[lithia::test]
async fn a_question_mark_leaves_a_typed_body_that_returns_a_call() {
    let text: SourceHandle<String> = node!(String::from("7"));
    let plain: DerivedHandle<Option<u32>> = node!(|text| -> Option<u32> {
        let digit: u32 = text.get().chars().next()?.to_digit(10)?;
        digit.checked_mul(2)
    });
    let marked: DerivedHandle<Option<u32>> = node!(async |text| -> Option<u32> {
        let digit: u32 = text.get().chars().next()?.to_digit(10)?;
        load_double(digit)
    });
    lithia::testing::settled(&marked).await;
    lithia::flush().await;
    assert_eq!((*plain.get(), *marked.get()), (Some(14), Some(14)));
    text.set(String::new());
    lithia::flush().await;
    assert_eq!((*plain.get(), *marked.get()), (None, None));
}

#[lithia::test]
async fn a_typed_body_awaits_the_future_it_returns() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let n: SourceHandle<u32> = node!(3);
    let named = node!(|n| -> String { load_named(*n.get()) });
    let gated = node!(|n| -> u32 {
        let (gate, n): (Arc<Notify>, u32) = (Arc::clone(gate), *n.get());
        async move {
            gate.notified().await;
            n
        }
    });
    let one_of = node!(|n| -> String {
        if *n.get() > 5 {
            return load_named(100);
        }
        match *n.get() {
            0 => load_named(0),
            other => load_named(other + 1),
        }
    });
    lithia::testing::settled(&named).await;
    lithia::testing::settled(&one_of).await;
    assert_eq!((named.get().as_str(), one_of.get().as_str()), ("user-3", "user-4"));
    assert!(*gated.node.state().get() == State::Pending);
    gate.notify_one();
    lithia::testing::settled(&gated).await;
    assert_eq!(*gated.get(), 3);
    n.set(6);
    lithia::testing::settled(&one_of).await;
    assert_eq!(one_of.get().as_str(), "user-100");
}

trait Doubles: Send + Sync {
    fn double(&self) -> u32;
}

struct Number(u32);

impl Doubles for Number {
    fn double(&self) -> u32 {
        self.0 * 2
    }
}

struct Zero;

impl Doubles for Zero {
    fn double(&self) -> u32 {
        0
    }
}

fn boxed(n: u32) -> Arc<Number> {
    Arc::new(Number(n))
}

#[lithia::test]
async fn a_typed_body_keeps_what_it_returns_as_its_type() {
    let n: SourceHandle<u32> = node!(3);
    let nothing = || -> Arc<dyn Doubles> { Arc::new(Zero) };
    let made = node!(|n| -> Arc<dyn Doubles> { Arc::new(Number(*n.get())) }, { init: nothing() });
    let called = node!(|n| -> Arc<dyn Doubles> { boxed(*n.get()) }, { init: nothing() });
    let one_of = node!(|n| -> Arc<dyn Doubles> { if *n.get() > 5 { Arc::new(Zero) } else { boxed(*n.get()) } }, { init: nothing() });
    let same: Arc<dyn Fn(u32) -> u32 + Send + Sync> = Arc::new(|x: u32| x);
    let function = node!(|n| -> Arc<dyn Fn(u32) -> u32 + Send + Sync> {
        let n: u32 = *n.get();
        Arc::new(move |x| x + n)
    }, { init: same });
    let parsed = node!(|n| -> u64 { n.get().to_string().parse().unwrap() });
    let digits = node!(|n| -> Vec<char> { n.get().to_string().chars().collect() });
    let later = node!(|n| -> Vec<char> {
        let n: u32 = *n.get();
        async move { n.to_string().chars().collect() }
    });
    lithia::testing::settled(&later).await;
    lithia::flush().await;
    assert_eq!((made.get().double(), called.get().double(), one_of.get().double()), (6, 6, 6));
    assert_eq!((function.get()(4), *parsed.get()), (7, 3));
    assert_eq!((digits.get().as_slice(), later.get().as_slice()), (&['3'][..], &['3'][..]));
}

#[lithia::test]
async fn an_async_body_awaits_the_future_it_returns() {
    let n: SourceHandle<u32> = node!(3);
    let block: DerivedHandle<String> = node!(|n| async { load_named(*n.get()) });
    let marked: DerivedHandle<String> = node!(async |n| load_named(*n.get()));
    let typed = node!(async |n| -> String { load_named(*n.get()) });
    let after_another: DerivedHandle<String> = node!(|n| {
        let more: u32 = load().await;
        if more == 0 {
            return load_named(0);
        }
        load_named(*n.get() + more)
    });
    let source: SourceHandle<u32> = node!(async { load() });
    let branches: SourceHandle<u32> = node!(async { if load().await > 100 { 1 } else { load() } });
    let plain: SourceHandle<u32> = node!(async { seven() });
    lithia::testing::settled(&after_another).await;
    lithia::testing::settled(&typed).await;
    lithia_test::until(|| (*source.get(), *branches.get(), *plain.get()) == (11, 11, 7)).await;
    lithia_test::until(|| block.get().as_str() == "user-3" && marked.get().as_str() == "user-3").await;
    assert_eq!((typed.get().as_str(), after_another.get().as_str()), ("user-3", "user-14"));
}

/// As `load_named`, and unsafe to call only by its declaration.
unsafe fn load_unchecked(id: u32) -> impl Future<Output = String> + Send {
    load_named(id)
}

macro_rules! loading {
    ($id:expr) => {
        load_named($id)
    };
}

/// However the body writes what it returns, a future is awaited, as an emit of the same expression awaits it.
#[lithia::test]
async fn a_future_is_awaited_whatever_expression_returns_it() {
    let n: SourceHandle<u32> = node!(3);
    let typed: [DerivedHandle<String>; 4] = [
        node!(|n| -> String { loading!(*n.get()) }),
        node!(|n| -> String { unsafe { load_unchecked(*n.get()) } }),
        node!(|n| -> String {
            let pair = (load_named(*n.get()), 1);
            pair.0
        }),
        node!(|n| -> String {
            'named: {
                if *n.get() == 3 {
                    break 'named load_named(3);
                }
                load_named(0)
            }
        }),
    ];
    let sources: [SourceHandle<String>; 5] = [
        node!(async { loading!(3) }),
        node!(async { unsafe { load_unchecked(3) } }),
        node!(async {
            let pair = (load_named(3), 1);
            pair.0
        }),
        node!(async {
            'named: {
                if seven() == 7 {
                    break 'named load_named(3);
                }
                load_named(0)
            }
        }),
        node!({ emit { node: loading!(3) } }),
    ];
    let kept: DerivedHandle<(u32, String)> = node!(|n| async {
        let pair = ((*n.get(), String::from("kept")), 1);
        pair.0
    });
    for named in &typed {
        lithia::testing::settled(named).await;
        assert_eq!(named.get().as_str(), "user-3");
    }
    for named in &sources {
        lithia::testing::settled(named).await;
        assert_eq!(named.get().as_str(), "user-3");
    }
    lithia::testing::settled(&kept).await;
    assert_eq!(*kept.get(), (3, "kept".to_owned()));
}

#[lithia::test]
async fn a_body_that_emits_awaits_the_future_it_returns() {
    let n: SourceHandle<u32> = node!(3);
    let r = node!((a: u32) { emit { a: 1 }; load() });
    let s = node!((a: u32) async { emit { a: 2 }; load() });
    let t = node!(|n| -> String (a: u32) { emit { a: *n.get() }; load_named(*n.get()) });
    let v = node!(async |n| (a: u32) { emit { a: *n.get() }; load_named(*n.get()) });
    lithia_test::until(|| (*r.node.get(), *s.node.get()) == (11, 11)).await;
    lithia_test::until(|| t.node.get().as_str() == "user-3" && v.node.get().as_str() == "user-3").await;
    assert_eq!((*r.a.get(), *s.a.get(), *t.a.get(), *v.a.get()), (1, 2, 3, 3));
}

/// A function that is a value, so that a future it returns can be one.
type Loads = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = u32> + Send>> + Send + Sync>;

fn loads() -> Loads {
    Arc::new(|| Box::pin(load()))
}

struct LoadsOnce(u32);

impl IntoFuture for LoadsOnce {
    type Output = u32;
    type IntoFuture = Ready<u32>;

    fn into_future(self) -> Ready<u32> {
        ready(self.0)
    }
}

fn loads_once(value: u32) -> LoadsOnce {
    LoadsOnce(value)
}

/// A value of the type written is kept, though it could be awaited; parentheses keep what a body without a type returns.
#[lithia::test]
async fn a_value_that_could_be_awaited_is_kept_as_its_written_type() {
    let n: SourceHandle<u32> = node!(3);
    let kept = node!(|n| -> LoadsOnce { loads_once(*n.get()) }, { init: LoadsOnce(0) });
    let awaited = node!(|n| -> u32 { loads_once(*n.get()) });
    let parenthesized: DerivedHandle<LoadsOnce> = node!(|n| (loads_once(*n.get())), { init: LoadsOnce(0) });
    let function = node!(|n| -> Loads { loads() }, { init: loads() });
    lithia::testing::settled(&awaited).await;
    lithia::flush().await;
    assert_eq!((kept.get().0, *awaited.get(), parenthesized.get().0), (3, 3, 3));
    assert_eq!(function.get()().await, 11);
    drop(n);
}

fn loads_seven() -> LoadsOnce {
    LoadsOnce(7)
}

/// What `.await` takes and is no future itself is awaited however it reaches the node: each shorthand as its explicit form.
#[lithia::test]
async fn a_value_that_could_be_awaited_is_awaited_in_every_form() {
    let n: SourceHandle<u32> = node!(3);
    let given: [SourceHandle<u32>; 4] = [
        node!(loads_once(7)),
        node!({ emit { node: loads_once(7) } }),
        node!(loads_seven),
        node!({ emit { node: loads_seven } }),
    ];
    let fields = node!(short: loads_once(7), named: loads_seven, typed: u32 = loads_once(7));
    let outputs = node!((short, named, typed: u32) {
        emit { short: loads_once(7), named: loads_seven, typed: loads_once(7) };
    });
    let derived: [DerivedHandle<u32>; 4] = [
        node!(|n| loads_once(*n.get())),
        node!(|n| { emit { node: loads_once(*n.get()) } }),
        node!(|n| -> u32 { loads_once(*n.get()) }),
        node!(|n| -> u32 { emit { node: loads_once(*n.get()) } }),
    ];
    lithia_test::until(|| given.iter().all(|node: &SourceHandle<u32>| *node.get() == 7)).await;
    lithia_test::until(|| (*fields.short.get(), *fields.named.get(), *fields.typed.get()) == (7, 7, 7)).await;
    lithia_test::until(|| (*outputs.short.get(), *outputs.named.get(), *outputs.typed.get()) == (7, 7, 7)).await;
    lithia_test::until(|| derived.iter().all(|node: &DerivedHandle<u32>| *node.get() == 3)).await;
}
