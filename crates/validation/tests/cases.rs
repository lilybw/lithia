// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Validation cases A–AG (spec §13); Case AH lives in `compile.rs`.
//! Every case runs under the workspace's test timeout (`.cargo/config.toml`).

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lithia::{Accessor, Changes, DerivedNode, Ref, Setter, SourceNode, Status, node};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;

// Case A: nested creation and a write-back stop.
// Must compile, add exactly one element, run the expansion once and leave callcount at 1.
#[lithia::test]
async fn case_a_nested_creation() {
    let array: SourceNode<Vec<Accessor<i32>>> = node!(Vec::new());
    let callcount: SourceNode<i32> = node!(0);

    let _expansion: DerivedNode<()> = node!(|array| {
        callcount.update(|n: &i32| n + 1);
        let c: SourceNode<i32> = node!(42);
        println!("expansion memo run {}", callcount.get()); // prints 1: bodies see their own writes
        array.update(|old: &Vec<Accessor<i32>>| {
            // applied; `_expansion` itself is cut (7.4)
            let mut v: Vec<Accessor<i32>> = old.clone();
            v.push(c.accessor());
            v
        });
    });

    array.set(Vec::new());
    lithia::flush().await;

    assert_eq!(*callcount.get(), 1);
    assert_eq!(array.get().len(), 1);
}

// Case B: diamond.
#[lithia::test]
async fn case_b_diamond() {
    let a: SourceNode<i32> = node!(1);
    let b: DerivedNode<i32> = node!(|a| *a.get() + 1);
    let c: DerivedNode<i32> = node!(|a| *a.get() * 10);
    let runs: SourceNode<u32> = node!(0);
    let d: DerivedNode<i32> = node!(|b, c| {
        runs.update(|n: &u32| n + 1);
        *b.get() + *c.get()
    });
    lithia::flush().await;
    assert_eq!((*d.get(), *runs.get()), (12, 1));

    a.set(2);
    lithia::flush().await;
    assert_eq!((*d.get(), *runs.get()), (23, 2)); // one run per change, never 3 + 10 or 2 + 20
}

// Case C: clamping cycle.
#[lithia::test]
async fn case_c_clamp_cycle() {
    let x: SourceNode<i32> = node!(0);
    let runs: SourceNode<u32> = node!(0);
    let _clamp: DerivedNode<()> = node!(|x| {
        runs.update(|n: &u32| n + 1);
        if *x.get() > 10 {
            x.set(10);
        }
    });
    x.set(15);
    lithia::flush().await;
    assert_eq!((*x.get(), *runs.get()), (10, 1)); // the write-back stops at x
}

// Case D: optimistic async.
#[lithia::test]
async fn case_d_optimistic_async() {
    let (tx, rx): (oneshot::Sender<()>, oneshot::Receiver<()>) = oneshot::channel();
    let gate: Arc<Mutex<Option<oneshot::Receiver<()>>>> = Arc::new(Mutex::new(Some(rx)));
    let id: SourceNode<u32> = node!(7);
    let name: DerivedNode<String> = node!(async |id| {
        let rx: Option<oneshot::Receiver<()>> = gate.lock().unwrap().take();
        if let Some(rx) = rx {
            rx.await.ok();
        }
        format!("user-{}", id.get())
    });
    let seen: SourceNode<Vec<String>> = node!(Vec::new());
    let _view: DerivedNode<()> = node!(|name| {
        let current: String = (*name.get()).clone();
        seen.update(|old: &Vec<String>| {
            let mut v: Vec<String> = old.clone();
            v.push(current);
            v
        });
    });
    lithia::flush().await; // `name` waits on the gate; `_view` ran on the prior value
    tx.send(()).unwrap(); // only now let the fetch finish
    lithia::test::settled(&name).await; // the async result, and the rerun it caused
    assert_eq!(*seen.get(), vec![String::new(), "user-7".to_string()]); // prior value, then the async result
}

// Case E: panic, recovery and resilience.
#[lithia::test]
async fn case_e_panic_and_resilience() {
    let n: SourceNode<i32> = node!(1);
    let inv: DerivedNode<i32> = node!(|n| 100 / *n.get());
    let strict: DerivedNode<i32> = node!(|inv| *inv.get() + 1, resilience = NONE);
    let lenient: DerivedNode<i32> = node!(|inv| *inv.get() + 2);
    lithia::flush().await;

    n.set(0); // integer division by zero panics
    lithia::flush().await;
    assert!(matches!(lithia::status(&inv), Status::Failed(_)));
    assert_eq!(*inv.get(), 100); // last successful value kept
    assert!(matches!(lithia::status(&strict), Status::Failed(_)));
    assert!(matches!(lithia::status(&lenient), Status::Ready));

    n.set(4);
    lithia::flush().await;
    assert_eq!((*inv.get(), *strict.get()), (25, 26));
    assert!(matches!(lithia::status(&strict), Status::Ready));
}

// Case F: ghosts.
#[lithia::test]
async fn case_f_ghosts_and_views() {
    let s: SourceNode<i32> = node!(1);
    let reader: Accessor<i32> = s.accessor();
    let writer: Setter<i32> = s.setter();
    let t: SourceNode<i32> = node!(5, disposed = MASK);
    let child: DerivedNode<i32> = node!(|s| *s.get() * 2);
    // node!(|writer| 0) would not compile: `Setter` does not implement `Readable`
    lithia::flush().await;

    lithia::dispose(&s);
    lithia::dispose(&s); // second disposal does nothing
    assert!(reader.try_get().is_err());
    assert!(writer.try_set(2).is_err());
    assert!(child.try_get().is_err()); // its only parent was freed, so the cascade took it too

    lithia::dispose(&t);
    assert_eq!(*t.get(), 5); // latest value stays readable
    assert!(t.try_set(6).is_err()); // writes fail under every policy
}

// Case G: async source node.
#[lithia::test]
async fn case_g_async_source() {
    let user: SourceNode<String> = node!(
        async {
            tokio::time::sleep(Duration::from_millis(10)).await;
            "loaded".to_string()
        },
        init = "guest".to_string()
    );
    assert!(matches!(lithia::status(&user), Status::Pending));
    assert_eq!(user.get().as_str(), "guest"); // initial value while pending
    lithia::test::settled(&user).await;
    assert_eq!(user.get().as_str(), "loaded");

    let slow: SourceNode<u32> = node!(async {
        tokio::time::sleep(Duration::from_millis(10)).await;
        1
    });
    slow.set(2); // supersedes the pending block, which is aborted
    lithia::test::settled(&slow).await;
    assert_eq!(*slow.get(), 2);
}

// Case H: sibling of a write cycle.
#[lithia::test]
async fn case_h_cycle_sibling() {
    let x: SourceNode<i32> = node!(0);
    let _clamp: DerivedNode<()> = node!(|x| if *x.get() > 10 {
        x.set(10);
    });
    let shown: DerivedNode<i32> = node!(|x| *x.get());
    x.set(15);
    lithia::flush().await;
    assert_eq!(*shown.get(), 10); // the sibling's final value is the clamped one; it may briefly see 15 first
}

// Case I: returning a derived node.
fn counter() -> DerivedNode<i32> {
    let c: SourceNode<i32> = node!(0);
    node!(|c| *c.get() + 1)
}

#[lithia::test]
async fn case_i_returned_memo() {
    let m: DerivedNode<i32> = counter();
    lithia::flush().await;
    assert_eq!(*m.get(), 1);
    assert!(matches!(lithia::status(&m), Status::Ready)); // `c` lives as long as `m` holds it
}

// Case J: an effect lives while its parent can change.
#[lithia::test]
async fn case_j_an_effect_lives_while_its_parent_can_change() {
    let count: SourceNode<i32> = node!(0);
    let runs: SourceNode<u32> = node!(0);
    node!(|count| runs.update(|n: &u32| n + 1)); // lives while `count` is held
    let base: usize = lithia::test::live_nodes().await;
    {
        let local: SourceNode<i32> = node!(0);
        node!(|local| runs.update(|n: &u32| n + 1)); // writing `runs` does not keep it alive
        lithia::flush().await;
        assert_eq!(lithia::test::live_nodes().await, base + 2);
    } // `local` drops here, and its effect is freed with it
    assert_eq!(lithia::test::live_nodes().await, base);
    count.set(1);
    lithia::flush().await;
    assert_eq!(*runs.get(), 3);
}

#[lithia::test]
async fn case_k_generator() {
    let count_to: SourceNode<u32> = node!(3);
    let tick: DerivedNode<u32> = node!(|count_to| {
        for i in 1..=*count_to.get() {
            yield i;
        }
    });
    let seen: SourceNode<Vec<u32>> = node!(Vec::new());
    let _log: DerivedNode<()> = node!(|tick| {
        let t: u32 = *tick.get();
        seen.update(|old: &Vec<u32>| {
            let mut v: Vec<u32> = old.clone();
            v.push(t);
            v
        });
    });
    lithia::test::settled(&tick).await; // waits for the generator to end
    assert_eq!(*tick.get(), 3);
    assert_eq!(seen.get().last(), Some(&3)); // a slow child may skip items, but the last one always lands

    count_to.set(2);
    lithia::test::settled(&tick).await;
    assert_eq!(*tick.get(), 2); // the rerun replaced the generator
}

// Case L: yielding before an await.
#[lithia::test]
async fn case_l_yield() {
    let (tx, rx): (oneshot::Sender<()>, oneshot::Receiver<()>) = oneshot::channel();
    let gate: Arc<Mutex<Option<oneshot::Receiver<()>>>> = Arc::new(Mutex::new(Some(rx)));
    let url: SourceNode<String> = node!("a".to_string());
    let status: DerivedNode<String> = node!(async |url| {
        yield "loading".to_string();
        let rx: Option<oneshot::Receiver<()>> = gate.lock().unwrap().take();
        if let Some(rx) = rx {
            rx.await.ok();
        }
        yield format!("done: {}", url.get());
    });
    lithia::flush().await; // runs until the body waits on the gate
    assert_eq!(status.get().as_str(), "loading"); // the first yield published
    assert!(matches!(lithia::status(&status), Status::Ready)); // Ready, though the run continues
    tx.send(()).unwrap();
    lithia::test::settled(&status).await;
    assert_eq!(status.get().as_str(), "done: a");
}

// Case M: clamping through a memo.
#[lithia::test]
async fn case_m_clamp_through_memo() {
    let x: SourceNode<i32> = node!(0);
    let doubled: DerivedNode<i32> = node!(|x| *x.get() * 2);
    let _clamp: DerivedNode<()> = node!(|doubled| if *doubled.get() > 20 {
        x.set(10);
    });
    x.set(15);
    lithia::flush().await;
    assert_eq!((*x.get(), *doubled.get()), (10, 20)); // the pure node reruns; only the writer is cut
}

// Case N: node created mid-propagation.
#[lithia::test(flavor = "multi_thread", worker_threads = 2)]
async fn case_n_created_mid_propagation() {
    // The bodies wait on the test, never on each other (spec §11). `slow` lives on a runtime of its
    // own, so neither body's run waits in a task behind the other's.
    let other: Other =
        Other(Some(tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap()));
    let (started_tx, mut started_rx): (UnboundedSender<()>, UnboundedReceiver<()>) = unbounded_channel();
    let (made_tx, mut made_rx): (UnboundedSender<()>, UnboundedReceiver<()>) = unbounded_channel();
    let (slow_tx, slow_rx): (mpsc::Sender<()>, mpsc::Receiver<()>) = mpsc::channel();
    let (make_tx, make_rx): (mpsc::Sender<()>, mpsc::Receiver<()>) = mpsc::channel();
    let slow_rx: Arc<Mutex<mpsc::Receiver<()>>> = Arc::new(Mutex::new(slow_rx));
    let make_rx: Arc<Mutex<mpsc::Receiver<()>>> = Arc::new(Mutex::new(make_rx));
    let base: usize = lithia::test::live_nodes().await;
    let a: SourceNode<i32> = node!(1);
    let slow: DerivedNode<i32> = {
        let _entered: tokio::runtime::EnterGuard<'_> = other.0.as_ref().unwrap().enter();
        node!(|a| {
            started_tx.send(()).unwrap();
            // Still running while `m` is created; blocking hands the worker's queue on.
            tokio::task::block_in_place(|| slow_rx.lock().unwrap().recv().unwrap());
            *a.get()
        })
    };
    let holder: SourceNode<Option<DerivedNode<i32>>> = node!(None);
    let m_runs: SourceNode<u32> = node!(0);
    let _maker: DerivedNode<()> = node!(|a| {
        let _ = a.get();
        tokio::task::block_in_place(|| make_rx.lock().unwrap().recv().unwrap());
        holder.set(Some(node!(|slow| {
            m_runs.update(|n: &u32| n + 1);
            *slow.get() + 1
        })));
        made_tx.send(()).unwrap();
    });
    started_rx.recv().await.unwrap(); // `slow`'s first run is in flight
    make_tx.send(()).unwrap();
    made_rx.recv().await.unwrap(); // `_maker` has created `m` meanwhile
    slow_tx.send(()).unwrap();
    lithia::flush().await;
    let m: DerivedNode<i32> = (*holder.get()).clone().expect("set by _maker");
    assert_eq!(*m.get(), 2);
    assert_eq!(*m_runs.get(), 1, "`m`'s entry waited on `slow`'s in-flight run, so `m` ran once, after it");
    drop((a, slow, holder, m_runs, _maker, m));
    assert_eq!(lithia::test::live_nodes().await, base); // nothing holds itself
}

/// A second runtime, shut down without blocking when dropped within the test's own.
struct Other(Option<tokio::runtime::Runtime>);

impl Drop for Other {
    fn drop(&mut self) {
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_background();
        }
    }
}

// Case O: a run that yields nothing.
#[lithia::test]
async fn case_o_yield_nothing() {
    let on: SourceNode<bool> = node!(true);
    let last: DerivedNode<u32> = node!(
        |on| {
            if *on.get() {
                yield 7;
            }
        },
        init = 1
    );
    lithia::test::settled(&last).await;
    assert_eq!(*last.get(), 7);

    on.set(false); // this run yields nothing
    lithia::test::settled(&last).await;
    assert_eq!(*last.get(), 7); // the latest item stays
    assert!(matches!(lithia::status(&last), Status::Ready));
}

#[lithia::test]
#[allow(clippy::let_with_type_underscore)]
async fn named_output_nodes_keep_initial_values_until_emitted() {
    // The macro returns a block-local anonymous bundle type, so `_` is the only writable type.
    #[derive(Debug, PartialEq, Eq)]
    struct NotClone(u32);

    let choose_left: SourceNode<bool> = node!(true);
    let outputs: _ = node!(|choose_left| (left { init: NotClone(10) }, right { init: NotClone(20) }) {
        if *choose_left.get() {
            emit { left: NotClone(11) };
        } else {
            emit right <- NotClone(21);
        }
    });
    let left: DerivedNode<NotClone> = outputs.left;
    let right: DerivedNode<NotClone> = outputs.right;

    lithia::test::settled(&left).await;
    lithia::test::settled(&right).await;
    assert_eq!(left.get().0, 11);
    assert_eq!(right.get().0, 20);

    choose_left.set(false);
    lithia::test::settled(&right).await;
    assert_eq!(left.get().0, 11);
    assert_eq!(right.get().0, 21);
}

#[lithia::test]
#[allow(clippy::let_with_type_underscore)]
async fn source_output_nodes_run_the_body_once() {
    // The macro returns a block-local anonymous bundle type, so `_` is the only writable type.
    #[derive(Debug, PartialEq, Eq)]
    struct NotClone(u32);

    let direct: _ = node!(left: NotClone(5), right: NotClone(6));
    assert_eq!(direct.left.get().0, 5);
    assert_eq!(direct.right.get().0, 6);

    let body_runs: SourceNode<u32> = node!(0);
    let outputs: _ = node!((left: NotClone(1), right: NotClone(2)) {
        body_runs.update(|runs: &u32| runs + 1);
        emit { left: NotClone(3), right: NotClone(4) };
    });

    assert_eq!(*body_runs.get(), 1);
    assert_eq!(outputs.left.get().0, 3);
    assert_eq!(outputs.right.get().0, 4);

    let input: SourceNode<u32> = node!(5);
    let copied: DerivedNode<u32> = node!(|input| {
        let output: _ = node!((value: 0) {
            emit { value: *input.get() };
        });
        *output.value.get()
    });
    lithia::test::settled(&copied).await;
    assert_eq!(*copied.get(), 5);

    input.set(9);
    lithia::test::settled(&copied).await;
    assert_eq!(*copied.get(), 9);

    let async_input: SourceNode<u32> = node!(3);
    let bias: u32 = 6;
    let async_outputs: _ = node!(async move |async_input| (value { init: 0 }) {
        tokio::task::yield_now().await;
        emit value <- bias + *async_input.get();
    });
    let value: DerivedNode<u32> = async_outputs.value;
    lithia_test::until(|| *value.get() == 9).await;
    assert_eq!(*value.get(), 9);
}

// Case P: unconditional write-back.
#[lithia::test]
async fn case_p_unconditional_writeback() {
    let x: SourceNode<i32> = node!(0);
    let doubled: DerivedNode<i32> = node!(|x| *x.get() * 2);
    let _back: DerivedNode<()> = node!(|doubled| x.set(*doubled.get() / 2 + 1));
    x.set(5);
    lithia::flush().await; // returns: the writer check applies at every step
    assert_eq!((*x.get(), *doubled.get()), (6, 12));
}

// Case Q: a cut scoped to its item.
#[lithia::test]
async fn case_q_cut_scoped_to_its_item() {
    let tick: SourceNode<u32> = node!(async {
        for i in 1..=2u32 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            yield i;
        }
    });
    let prefs: SourceNode<u32> = node!(0);
    let audit: SourceNode<u32> = node!(0);
    let login: DerivedNode<u32> = node!(|tick, prefs| {
        if *tick.get() == 1 {
            audit.set(1);
        } // writes on item 1 only
        *prefs.get()
    });
    let _sync: DerivedNode<()> = node!(|login, tick| if *tick.get() == 2 {
        prefs.set(42);
    });
    lithia::test::settled(&tick).await;
    assert_eq!(*login.get(), 42); // item 2's epoch inherits tick's empty writer set, not item 1's
}

// Case R: an equal parent stops propagation.
#[lithia::test]
async fn case_r_equal_parent_stops_propagation() {
    let a: SourceNode<i32> = node!(1);
    let parity: DerivedNode<i32> = node!(|a| *a.get() % 2, equals = lithia::eq);
    let runs: SourceNode<u32> = node!(0);
    let _e: DerivedNode<()> = node!(|parity| runs.update(|n: &u32| n + 1));
    lithia::flush().await;
    a.set(3); // parity stays 1
    lithia::flush().await;
    assert_eq!(*runs.get(), 1); // `_e` was released as unchanged
}

// Case S: a loop through node creation is cut.
#[lithia::test]
async fn case_s_loop_through_creation() {
    let n: SourceNode<u32> = node!(0);
    let _holder: DerivedNode<Option<DerivedNode<()>>> = node!(|n| { Some(node!(|n| n.update(|v: &u32| v + 1))) });
    lithia::flush().await; // returns: the child the rerun makes writes under the first child's lineage
    assert_eq!(*n.get(), 1);
}

// Case T: a refused writer releases its children.
#[lithia::test]
async fn case_t_cut_writer_releases_children() {
    let x: SourceNode<i32> = node!(0);
    let y: SourceNode<i32> = node!(0);
    let doubled: DerivedNode<i32> = node!(|x| *x.get() * 2);
    let clamp: DerivedNode<bool> = node!(|doubled| {
        let over: bool = *doubled.get() > 20;
        if over {
            x.set(10);
        }
        over
    });
    let shown: DerivedNode<i32> = node!(|clamp, y| *y.get());
    x.set(15);
    lithia::flush().await; // returns only because the refused `clamp` settles unchanged
    assert!(!*clamp.get()); // then it reran once the epoch settled, on doubled = 20 (7.4)
    y.set(1);
    lithia::flush().await;
    assert_eq!(*shown.get(), 1); // and `shown` still follows `y`
}

// Case U: a loader feeds its creator.
#[lithia::test]
async fn case_u_loader_feeds_its_creator() {
    let base: usize = lithia::test::live_nodes().await;
    let id: SourceNode<u32> = node!(1);
    let cache: SourceNode<Option<String>> = node!(None, equals = lithia::eq);
    let view: DerivedNode<(String, Option<DerivedNode<()>>)> = node!(|id, cache| {
        let current: Option<String> = (*cache.get()).clone();
        let loader: Option<DerivedNode<()>> = match current.as_ref() {
            Some(_) => None,
            None => Some(node!(async |id| {
                tokio::time::sleep(Duration::from_millis(10)).await;
                cache.set(Some(format!("user-{}", id.get())));
            })),
        };
        (current.unwrap_or_else(|| "loading".to_string()), loader)
    });
    lithia::test::settled(&view).await;
    assert_eq!(view.get().0, "user-1"); // the loader's write reruns `view`: a creator is not in its child's writer set
    drop((id, cache, view));
    assert_eq!(lithia::test::live_nodes().await, base); // nothing holds itself
}

// Case V: reflow reruns children on an equal value.
#[lithia::test]
async fn case_v_reflow() {
    let a: SourceNode<i32> = node!(1, equals = lithia::eq);
    let runs: SourceNode<u32> = node!(0);
    let _child: DerivedNode<()> = node!(|a| runs.update(|n: &u32| n + 1));
    lithia::flush().await;
    a.set(1); // equal, so nothing propagates
    lithia::flush().await;
    assert_eq!(*runs.get(), 1);
    lithia::reflow(&a); // raises the version: the child reruns on the same value
    lithia::flush().await;
    assert_eq!(*runs.get(), 2);
}

// Case W: reflow from a node's own body.
#[lithia::test]
async fn case_w_reflow_from_its_own_body() {
    let base: usize = lithia::test::live_nodes().await;
    let me: SourceNode<Option<DerivedNode<u32>>> = node!(None);
    let tick: SourceNode<u32> = node!(0, no_equals);
    let body_runs: SourceNode<u32> = node!(0);
    let child_runs: SourceNode<u32> = node!(0);
    let node: DerivedNode<u32> = node!(
        |tick| {
            body_runs.update(|n: &u32| n + 1);
            if let Some(handle) = &*me.get() {
                lithia::reflow(handle);
            }
            *tick.get()
        },
        equals = lithia::eq
    );
    let _child: DerivedNode<()> = node!(|node| child_runs.update(|n: &u32| n + 1));
    lithia::flush().await;
    me.set(Some(node.clone())); // a value cycle, broken at the end (10.1)
    tick.set(0); // the same value: only the reflow can reach the child
    lithia::flush().await;
    assert_eq!((*body_runs.get(), *child_runs.get()), (2, 2)); // the node did not rerun itself; its child did
    me.set(None);
    lithia::flush().await;
    drop((me, tick, body_runs, child_runs, node, _child));
    assert_eq!(lithia::test::live_nodes().await, base); // nothing holds itself
}

// Case X: defer feeds a value back on purpose.
#[lithia::test]
async fn case_x_defer_feeds_back_on_purpose() {
    let x: SourceNode<u32> = node!(0);
    let runs: SourceNode<u32> = node!(0);
    let _bump: DerivedNode<()> = node!(|x| {
        runs.update(|n: &u32| n + 1);
        if *x.get() == 0 {
            let later: SourceNode<u32> = x.clone();
            lithia::defer(move || later.set(1)); // runs after this epoch settles, in a fresh one (6.3)
        }
    });
    let mut seen: Changes<u32> = runs.changes();
    while let Some(n) = seen.next().await {
        if *n == 2 {
            break;
        } // `_bump` reran: a deferred write is not cut; a cut would time out
    }
    assert_eq!(*x.get(), 1);
}

// Case Y: changes() yields the current value first and ends at disposal.
#[lithia::test]
async fn case_y_changes() {
    let n: SourceNode<u32> = node!(1);
    let mut stream: Changes<u32> = n.changes();
    assert_eq!(*stream.next().await.unwrap(), 1); // the current value first
    n.set(2);
    assert_eq!(*stream.next().await.unwrap(), 2);
    lithia::dispose(&n);
    assert!(stream.next().await.is_none()); // the stream ends with the node (10.5)
}

// Case Z: modify publishes a changed copy.
#[lithia::test]
async fn case_z_modify() {
    let history: SourceNode<Vec<u32>> = node!(Vec::new(), equals = lithia::eq);
    let runs: SourceNode<u32> = node!(0);
    let _watch: DerivedNode<()> = node!(|history| runs.update(|n: &u32| n + 1));
    lithia::flush().await;
    let before: Ref<Vec<u32>> = history.get();
    history.modify(|v: &mut Vec<u32>| v.push(1));
    lithia::flush().await;
    assert_eq!(*history.get(), vec![1]);
    assert!(before.is_empty()); // a reader's old value never changes under it (6.1)
    assert_eq!(*runs.get(), 2);
    history.modify(|_v: &mut Vec<u32>| {}); // an equal result propagates nothing (6.4)
    lithia::flush().await;
    assert_eq!(*runs.get(), 2);
}

// Case AA: spawn_blocking from a body.
#[lithia::test]
async fn case_aa_spawn_blocking_from_a_body() {
    let input: SourceNode<u32> = node!(3);
    let result: SourceNode<u32> = node!(0);
    let runs: SourceNode<u32> = node!(0);
    let work: DerivedNode<()> = node!(async |input, result| {
        runs.update(|n: &u32| n + 1);
        let (n, out): (u32, SourceNode<u32>) = (*input.get(), result.clone());
        lithia::spawn_blocking(move || out.set(n * n)).await.unwrap(); // one of this run's deliveries (7.1)
    });
    lithia::test::settled(&work).await;
    assert_eq!((*result.get(), *runs.get()), (9, 1)); // the write-back is attributed, so `work` is cut
}

// Case AB: `resilience = PARTIAL` fails only when every parent has failed.
#[lithia::test]
async fn case_ab_partial_resilience() {
    let a: SourceNode<i32> = node!(1);
    let b: SourceNode<i32> = node!(1);
    let inv_a: DerivedNode<i32> = node!(|a| 100 / *a.get());
    let inv_b: DerivedNode<i32> = node!(|b| 100 / *b.get());
    let sum: DerivedNode<i32> = node!(|inv_a, inv_b| *inv_a.get() + *inv_b.get(), resilience = PARTIAL);
    lithia::flush().await;
    a.set(0); // one parent fails
    lithia::flush().await;
    assert!(matches!(lithia::status(&sum), Status::Ready));
    b.set(0); // now every parent has
    lithia::flush().await;
    assert!(matches!(lithia::status(&sum), Status::Failed(_)));
}

// Case AC: a ghost with a surviving child.
#[lithia::test]
async fn case_ac_ghost_with_a_surviving_child() {
    let kept: SourceNode<i32> = node!(1);
    let doomed: SourceNode<i32> = node!(10, disposed = PEND);
    let both: DerivedNode<i32> = node!(|kept, doomed| *kept.get() + *doomed.get());
    lithia::flush().await;
    lithia::dispose(&doomed); // `both` survives through `kept` (10.4)
    lithia::flush().await;
    assert!(matches!(lithia::status(&doomed), Status::Pending)); // `PEND` shows a parent pending forever
    kept.set(2);
    lithia::flush().await;
    assert_eq!(*both.get(), 12); // the ghost still reads its last value
    assert!(matches!(lithia::status(&both), Status::Ready)); // a pending parent fails nobody
}

// Case AD: a ghost under `disposed = MASK` or `disposed = PEND` fails no child, whatever its resilience.
#[lithia::test]
async fn case_ad_kept_ghosts_fail_no_child() {
    let masked: SourceNode<i32> = node!(1, disposed = MASK);
    let pending: SourceNode<i32> = node!(2, disposed = PEND);
    let k: SourceNode<i32> = node!(10);
    let strict: DerivedNode<i32> =
        node!(|masked, pending, k| *masked.get() + *pending.get() + *k.get(), resilience = NONE);
    lithia::flush().await;
    lithia::dispose(&masked);
    lithia::dispose(&pending); // `strict` survives through `k` (10.4)
    k.set(20);
    lithia::flush().await;
    assert_eq!(*strict.get(), 23); // both ghosts read their last values
    assert!(matches!(lithia::status(&strict), Status::Ready));
}

// Case AE: a panicking body still propagates its writes.
#[lithia::test]
async fn case_ae_panic_still_propagates_writes() {
    let go: SourceNode<bool> = node!(false);
    let log: SourceNode<Vec<&'static str>> = node!(Vec::new());
    let faulty: DerivedNode<()> = node!(|go| {
        if *go.get() {
            log.update(|v: &Vec<&'static str>| {
                let mut w: Vec<&'static str> = v.clone();
                w.push("before the panic");
                w
            });
            panic!("boom");
        }
    });
    let seen: SourceNode<usize> = node!(0);
    let _reader: DerivedNode<()> = node!(|log| seen.set(log.get().len()));
    lithia::flush().await;
    go.set(true);
    lithia::flush().await;
    assert_eq!(*seen.get(), 1); // the write before the panic propagated (6.2)
    assert!(matches!(lithia::status(&faulty), Status::Failed(_)));
}

// Case AF: live_nodes catches a value cycle.
#[lithia::test]
async fn case_af_live_nodes_catch_a_value_cycle() {
    let base: usize = lithia::test::live_nodes().await;
    {
        let _tmp: SourceNode<i32> = node!(0);
    }
    assert_eq!(lithia::test::live_nodes().await, base); // freed when its last handle dropped
    {
        let holder: SourceNode<Option<DerivedNode<bool>>> = node!(None);
        let child: DerivedNode<bool> = node!(|holder| holder.get().is_some());
        holder.set(Some(child.clone())); // the holder's value holds its own subscriber (10.1)
        lithia::flush().await;
    }
    assert_eq!(lithia::test::live_nodes().await, base + 2); // the cycle leaked, and the count shows it
}

// Case AG: a graph spanning two runtimes.
#[test]
fn case_ag_graph_across_runtimes() {
    let rt_a: tokio::runtime::Runtime = tokio::runtime::Runtime::new().unwrap();
    let rt_b: tokio::runtime::Runtime = tokio::runtime::Runtime::new().unwrap();
    let src: SourceNode<i32> = rt_a.block_on(async { node!(1) });
    let doubled: DerivedNode<i32> = rt_b.block_on(async { node!(|src| *src.get() * 2) });
    rt_a.block_on(async {
        src.set(5);
        lithia::flush().await; // waits for `doubled`, whose runs stay on rt_b (11.3)
    });
    assert_eq!(*doubled.get(), 10);
}
