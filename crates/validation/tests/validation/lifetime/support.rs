// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What keeps a node alive, and what doesn't.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use lithia::{Accessor, DerivedHandle, SourceHandle, State, node};
use lithia_test::until;
use tokio::sync::{mpsc, oneshot};

use crate::common::bump;

fn counter() -> DerivedHandle<i32> {
    let c: SourceHandle<i32> = node!(0);
    node!(|c| *c.get() + 1)
}

/// Case I: returning a derived node: the node keeps its parents alive (spec §10.1).
#[lithia::test]
async fn case_i_returned_memo() {
    let m: DerivedHandle<i32> = counter();
    lithia::flush().await;
    assert_eq!(*m.get(), 1);
    assert!(m.node.state().get() == State::Ready); // `c` lives as long as `m` holds it
}

/// Case J: an effect lives while its parent can change (spec §10.1).
#[lithia::test]
async fn case_j_an_effect_lives_while_its_parent_can_change() {
    let count: SourceHandle<i32> = node!(0);
    let runs: SourceHandle<u32> = node!(0);
    node!(|count| runs.update(|n: &u32| n + 1)); // lives while `count` is held
    let base: usize = lithia::testing::live_nodes().await;
    {
        let local: SourceHandle<i32> = node!(0);
        node!(|local| runs.update(|n: &u32| n + 1)); // writing `runs` does not keep it alive
        lithia::flush().await;
        assert_eq!(lithia::testing::live_nodes().await, base + 2);
    } // `local` drops here, and its effect is freed with it
    assert_eq!(lithia::testing::live_nodes().await, base);
    count.set(1);
    lithia::flush().await;
    assert_eq!(*runs.get(), 3);
}

/// Case AI: the motivating example: an effect needs no handle, and lives while its parent can change (spec §10.1).
#[lithia::test]
async fn case_ai_an_effect_needs_no_handle() {
    let printed: SourceHandle<u32> = node!(0);
    let parent: SourceHandle<i32> = node!(5);
    node!(|parent| {
        println!("Value is: {}", parent.get());
        printed.update(bump);
    });
    lithia::flush().await;
    parent.set(6);
    lithia::flush().await;
    assert_eq!(*printed.get(), 2);
}

// The same under a runtime lithia did not start.
#[tokio::test]
async fn case_ai_under_a_plain_tokio_runtime() {
    let printed: SourceHandle<u32> = node!(0);
    let parent: SourceHandle<i32> = node!(5);
    node!(|parent| {
        println!("Value is: {}", parent.get());
        printed.update(bump);
    });
    lithia::testing::settled(&parent).await;
    parent.set(6);
    lithia::testing::settled(&parent).await;
    assert_eq!(*printed.get(), 2);
}

/// Case AJ: a writer keeps its target's watchers alive (spec §10.1).
#[lithia::test]
async fn case_aj_a_writer_keeps_its_targets_watcher_alive() {
    let seen: SourceHandle<i32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let a: SourceHandle<i32> = node!(1);
    let x: SourceHandle<i32> = node!(0);
    node!(|a| x.set(*a.get() * 10)); // writes `x` while `a` is held
    node!(|x| seen.set(*x.get())); // `x`'s watcher, without a handle
    lithia::flush().await;
    assert_eq!(*seen.get(), 10);
    drop(x);
    assert_eq!(lithia::testing::live_nodes().await, base + 4); // nothing holds `x`, but its writer lives
    a.set(2);
    lithia::flush().await;
    assert_eq!(*seen.get(), 20);
    drop(a);
    assert_eq!(lithia::testing::live_nodes().await, base); // the writer goes, and the watcher with it
}

/// Case AK: a reader keeps nothing alive (spec §10.1).
#[lithia::test]
async fn case_ak_a_reader_keeps_nothing_alive() {
    let clock: SourceHandle<u64> = node!(0);
    let seen: SourceHandle<i32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    {
        let temp: SourceHandle<i32> = node!(20);
        node!(|clock| println!("{} at {}", temp.get(), clock.get())); // only reads `temp`
        node!(|temp| seen.set(*temp.get())); // `temp`'s other watcher
        lithia::flush().await;
        assert_eq!(lithia::testing::live_nodes().await, base + 3);
    }
    // The reader still holds `temp`, but gives its watcher nothing.
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    clock.set(1);
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
}

/// Case AN: an async source block runs to its end, whoever holds it (spec §8, §10.1).
// Nobody has to hold it.
#[lithia::test]
async fn case_an_a_discarded_async_block_runs_to_its_end() {
    let ran: SourceHandle<bool> = node!(false);
    let base: usize = lithia::testing::live_nodes().await;
    node!(async {
        tokio::task::yield_now().await;
        ran.set(true)
    });
    until(|| *ran.get()).await;
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base);
}

// An async block feeding `t` keeps `t`'s watcher alive until it ends, though its handle drops.
#[lithia::test]
async fn case_an_a_feeder_keeps_the_watcher_alive_until_it_ends() {
    let seen: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let t: SourceHandle<u32> = node!(0);
    node!(|t| seen.set(*t.get()));
    let (tx, mut rx): (mpsc::UnboundedSender<u32>, mpsc::UnboundedReceiver<u32>) = mpsc::unbounded_channel();
    let feeder: SourceHandle<()> = node!(async move {
        while let Some(value) = rx.recv().await {
            t.set(value);
        }
    }); // takes the only handle to `t`
    tx.send(5).unwrap();
    until(|| *seen.get() == 5).await;
    drop(feeder);
    assert_eq!(lithia::testing::live_nodes().await, base + 3);
    tx.send(6).unwrap();
    until(|| *seen.get() == 6).await;
    drop(tx);
    while lithia::testing::live_nodes().await != base {
        tokio::task::yield_now().await;
    }
}

// `node!(async |cfg| loop { … })` restarts when `cfg` changes, and ends with its next emission once nobody holds that.
#[lithia::test]
async fn case_an_a_loop_takes_the_state_it_serves_as_a_parent() {
    let ticks: SourceHandle<u32> = node!(0);
    let starts: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let cfg: SourceHandle<u64> = node!(1);
    node!(async |cfg| {
        starts.update(bump);
        loop {
            tokio::time::sleep(Duration::from_millis(*cfg.get())).await;
            ticks.update(bump);
            emit { node: () };
        }
    });
    until(|| *ticks.get() >= 2).await;
    cfg.set(2);
    until(|| *starts.get() == 2 && *ticks.get() >= 4).await; // restarted on the change
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    drop(cfg);
    while lithia::testing::live_nodes().await != base {
        tokio::task::yield_now().await;
    }
    let stopped: u32 = *ticks.get();
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(*ticks.get(), stopped);
}

/// Case AS: a two-way binding of `move` bodies holds itself, until one of its nodes is disposed of (spec §10.1, §10.4).
#[lithia::test]
async fn case_as_move_bodies_take_internal_handles() {
    let seen: SourceHandle<i32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let a: SourceHandle<i32> = node!(0, { equals: lithia::eq });
    let b: SourceHandle<i32> = node!(0, { equals: lithia::eq });
    let (from_a, to_b): (SourceHandle<i32>, SourceHandle<i32>) = (a.clone(), b.clone());
    node!(move |from_a| to_b.set(*from_a.get()));
    let (from_b, to_a): (SourceHandle<i32>, SourceHandle<i32>) = (b.clone(), a.clone());
    node!(move |from_b| to_a.set(*from_b.get()));
    lithia::flush().await;
    a.set(3);
    lithia::flush().await;
    assert_eq!(*b.get(), 3);
    b.set(4);
    lithia::flush().await;
    assert_eq!(*a.get(), 4);
    drop(b);
    assert_eq!(lithia::testing::live_nodes().await, base + 4); // each node of the cycle holds the next
    lithia::dispose(&a);
    drop(a);
    assert_eq!(lithia::testing::live_nodes().await, base);

    // A `move` body that takes the only handle to `b` keeps `b`'s watcher alive.
    let a: SourceHandle<i32> = node!(1);
    let b: SourceHandle<i32> = node!(0);
    node!(|b| seen.set(*b.get()));
    let from_a: SourceHandle<i32> = a.clone();
    node!(move |from_a| b.set(*from_a.get() * 2)); // takes the only handle to `b`
    lithia::flush().await;
    a.set(3);
    lithia::flush().await;
    assert_eq!((*seen.get(), lithia::testing::live_nodes().await), (6, base + 4));
    drop(a);
    assert_eq!(lithia::testing::live_nodes().await, base);
}

fn apply_once(cfg: u32, applied: &SourceHandle<u32>) {
    let applied: SourceHandle<u32> = applied.clone();
    let c: SourceHandle<u32> = node!(0);
    node!(|c| applied.set(*c.get()));
    c.set(cfg);
}

/// Case AU: an effect whose parents nobody holds runs once, on their last value, and is culled (spec §10.1).
#[lithia::test]
async fn case_au_an_effect_on_nothing_held_sees_the_last_write() {
    let applied: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    apply_once(7, &applied);
    until(|| *applied.get() == 7).await;
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base);
}

/// What Case AV's body sends out.
type Sent = (Accessor<u32>, Accessor<u32>);

/// Case AV: a handle a body sends out on a node that has ended holds its last value, and holds nothing else (spec §10.1).
#[lithia::test]
async fn case_av_a_sent_handle_on_a_node_that_has_ended_holds_its_last_value() {
    // A write that arrives through the accessor sent out isn't checked: an async block outside any body may still change its
    // node, so support would never let go of `m`. `x` is therefore a memo of `p`, which can change no more once `p` has gone.
    let trigger: SourceHandle<bool> = node!(false);
    let (w1_seen, w2_seen, below_seen): (SourceHandle<u32>, SourceHandle<u32>, SourceHandle<u32>) =
        (node!(0), node!(0), node!(0));
    let (out, mut sent): (mpsc::UnboundedSender<Sent>, mpsc::UnboundedReceiver<Sent>) = mpsc::unbounded_channel();
    let base: usize = lithia::testing::live_nodes().await;
    let p: SourceHandle<u32> = node!(1);
    let x: DerivedHandle<u32> = node!(|p| *p.get());
    node!(|x| w1_seen.set(*x.get()));
    let m: DerivedHandle<u32> = node!(|x| *x.get() * 10);
    node!(|trigger| {
        if *trigger.get() {
            let _ = out.send((x.accessor(), m.accessor())); // reads `x` and `m` only
        }
    }); // its captures keep `x` and `m` alive
    drop(m);
    p.set(2);
    lithia::flush().await;
    assert_eq!(*w1_seen.get(), 2);
    drop((x, p));
    // `x`'s watcher is freed; `x` and `m` have ended, and are captured.
    assert_eq!(lithia::testing::live_nodes().await, base + 4);
    trigger.set(true);
    let (xa, ma): Sent = sent.recv().await.unwrap();
    node!(|xa| w2_seen.set(*xa.get()));
    let s: SourceHandle<u32> = node!(0);
    node!(|ma, s| below_seen.set(*ma.get() + *s.get()));
    drop(ma);
    lithia::flush().await;
    assert_eq!((*w2_seen.get(), *below_seen.get()), (2, 20));
    assert_eq!(lithia::testing::live_nodes().await, base + 6, "the node on `xa` alone has run, and is freed");
    drop(s); // nothing but `s` could change the node below `m`
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 4);
    drop(xa);
    assert_eq!(lithia::testing::live_nodes().await, base + 4);
}

struct Conn {
    input: SourceHandle<u32>,
}

/// Case AW: self-support: a node whose value or captured `Arc` holds its parent's handle stays alive (spec §10.1).
#[lithia::test]
async fn case_aw_self_support() {
    let runs: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    {
        let a: SourceHandle<i32> = node!(1);
        let b: SourceHandle<i32> = node!(2);
        let _pick: DerivedHandle<Option<SourceHandle<i32>>> =
            node!(|a, b| Some(if *a.get() > 0 { a.clone() } else { b.clone() }));
        lithia::flush().await;
    }
    assert_eq!(lithia::testing::live_nodes().await, base + 3, "the selector holds itself through `a`");
    let base: usize = lithia::testing::live_nodes().await;
    {
        let a: SourceHandle<i32> = node!(1);
        let b: SourceHandle<i32> = node!(2);
        let pick: DerivedHandle<Option<SourceHandle<i32>>> =
            node!(|a, b| Some(if *a.get() > 0 { a.clone() } else { b.clone() }));
        lithia::flush().await;
        lithia::dispose(&pick);
    }
    assert_eq!(lithia::testing::live_nodes().await, base, "dispose frees it");
    {
        let a: SourceHandle<i32> = node!(1);
        let b: SourceHandle<i32> = node!(2);
        let _pick: DerivedHandle<Option<SourceHandle<i32>>> =
            node!(|a, b| Some(if *a.get() > 0 { a.clone() } else { b.clone() })).scoped();
        lithia::flush().await;
    }
    assert_eq!(lithia::testing::live_nodes().await, base, "scoped, it goes with its handles");
    {
        let conn: Arc<Conn> = Arc::new(Conn { input: node!(0) });
        let input: SourceHandle<u32> = conn.input.clone();
        node!(|input| {
            let _ = conn.input.get();
            runs.update(bump);
        });
        lithia::flush().await;
    }
    assert_eq!(lithia::testing::live_nodes().await, base + 2, "the effect holds its parent through the `Arc`");
    let base: usize = lithia::testing::live_nodes().await;
    {
        let conn: Arc<Conn> = Arc::new(Conn { input: node!(0) });
        let input: SourceHandle<u32> = conn.input.clone();
        node!(|input| {
            let _ = conn.input.get();
            runs.update(bump);
        });
        lithia::flush().await;
        lithia::dispose(&input);
    }
    assert_eq!(lithia::testing::live_nodes().await, base, "disposing the parent frees it");
}

/// A node whose value holds a block it made, where the block writes one of the node's own inputs.
#[lithia::test]
async fn case_aw_a_value_that_holds_a_writer_of_its_nodes_input() {
    let holding = || -> (SourceHandle<u32>, DerivedHandle<Option<SourceHandle<u32>>>) {
        let input: SourceHandle<u32> = node!(0);
        let holder: DerivedHandle<Option<SourceHandle<u32>>> = node!(|input| {
            let first: bool = *input.get() == 0;
            let block: SourceHandle<u32> = node!(
                async {
                    if *first {
                        input.set(1);
                    }
                    0
                },
                { key: 0u8 },
            );
            Some(block)
        });
        (input, holder)
    };
    let base: usize = lithia::testing::live_nodes().await;
    {
        let (input, _holder): (SourceHandle<u32>, DerivedHandle<Option<SourceHandle<u32>>>) = holding();
        lithia_test::until(|| *input.get() == 1).await;
        lithia::flush().await;
    }
    assert_eq!(lithia::testing::live_nodes().await, base + 3, "the block it holds is upstream of it");
    let base: usize = lithia::testing::live_nodes().await;
    {
        let (input, holder): (SourceHandle<u32>, DerivedHandle<Option<SourceHandle<u32>>>) = holding();
        lithia_test::until(|| *input.get() == 1).await;
        lithia::flush().await;
        lithia::dispose(&holder);
    }
    assert_eq!(lithia::testing::live_nodes().await, base, "dispose frees it");
    {
        let (input, holder): (SourceHandle<u32>, DerivedHandle<Option<SourceHandle<u32>>>) = holding();
        let _holder: DerivedHandle<Option<SourceHandle<u32>>> = holder.scoped();
        lithia_test::until(|| *input.get() == 1).await;
        lithia::flush().await;
    }
    assert_eq!(lithia::testing::live_nodes().await, base, "scoped, it goes with its handles");
}

fn reset(n: &SourceHandle<u32>) {
    n.set(0);
}

/// Case AX: a creator and a child that may write the creator's parent live on together (spec §10.1, §10.4).
#[lithia::test]
async fn case_ax_a_child_writing_its_creators_parent() {
    let base: usize = lithia::testing::live_nodes().await;
    for disposed in [true, false] {
        let p: SourceHandle<u32> = node!(1);
        node!(|p| {
            let _ = p.get();
            node!(|p| {
                if *p.get() > 100 {
                    reset(p); // passed to a function: a possible write
                }
            });
        });
        lithia::flush().await;
        p.set(200);
        lithia::flush().await;
        assert_eq!((*p.get(), lithia::testing::live_nodes().await), (0, base + 3));
        if disposed {
            lithia::dispose(&p);
        }
        drop(p);
        assert_eq!(lithia::testing::live_nodes().await, if disposed { base } else { base + 3 });
    }
}

/// Case AZ: an `Accessor` to a plain source node anchors nothing (spec §10.1).
#[lithia::test]
async fn case_az_an_escaping_accessor_anchors_nothing() {
    let seen: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let view: Accessor<u32> = {
        let local: SourceHandle<u32> = node!(5);
        node!(|local| seen.set(*local.get()));
        lithia::flush().await;
        local.accessor()
    };
    assert_eq!((*seen.get(), *view.get()), (5, 5));
    assert_eq!(lithia::testing::live_nodes().await, base + 1); // the watcher is freed; `local` is still readable
}

/// Case BC: a plain source node and an async source block behave alike (spec §8, §10.1).
#[lithia::test]
async fn case_bc_both_kinds_of_source_alike() {
    let seen: SourceHandle<u32> = node!(0);
    let tick: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    node!(1u32);
    node!(async { 1u32 });
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base, "discarded at the top level, both are freed");
    {
        let plain: SourceHandle<u32> = node!(2);
        let block: SourceHandle<u32> = node!(async { 3u32 });
        node!(|plain| seen.set(*plain.get()));
        node!(|block| seen.set(*block.get()));
        lithia::testing::settled(&block).await;
        assert_eq!(lithia::testing::live_nodes().await, base + 4);
    }
    assert_eq!(lithia::testing::live_nodes().await, base, "their handles gone, both free their watchers");
    let creator: DerivedHandle<()> = node!(|tick| {
        let _ = tick.get();
        node!(4u32);
        node!(async { 5u32 });
    });
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 3, "created in a body, both are held");
    tick.set(1);
    lithia::flush().await;
    assert_eq!(lithia::testing::live_nodes().await, base + 3, "until the creator's next run is decided");
    lithia::dispose(&creator);
    assert_eq!(lithia::testing::live_nodes().await, base);
}

/// Case BP: a handle a `move` block moves out counts as an outside handle once the block has ended (spec §4.2).
#[lithia::test]
async fn case_bp_a_handle_moved_out_of_a_block() {
    let seen: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let (tx, rx): (oneshot::Sender<SourceHandle<u32>>, oneshot::Receiver<SourceHandle<u32>>) = oneshot::channel();
    let t: SourceHandle<u32> = node!(3);
    let block: SourceHandle<()> = node!(async move {
        let _ = tx.send(t);
    });
    let moved: SourceHandle<u32> = rx.await.unwrap();
    let watcher: DerivedHandle<()> = node!(|moved| seen.set(*moved.get()));
    lithia::flush().await;
    drop((block, watcher)); // `moved` anchors `t`, so support keeps the watcher
    assert_eq!(lithia::testing::live_nodes().await, base + 2);
    moved.set(4);
    lithia::flush().await;
    assert_eq!(*seen.get(), 4);
    drop(moved);
    assert_eq!(lithia::testing::live_nodes().await, base);
}

/// Case BQ: an anchor on a node that has ended, which a body kept in memory, holds its last value and brings back nothing
/// that read it (spec §10.1).
#[lithia::test]
async fn case_bq_an_anchor_brings_no_ended_node_back() {
    let go: SourceHandle<u32> = node!(0);
    let slot: Arc<Mutex<Option<Accessor<u32>>>> = Arc::new(Mutex::new(None));
    let base: usize = lithia::testing::live_nodes().await;
    let p: SourceHandle<u32> = node!(1);
    let d: DerivedHandle<u32> = node!(|p| *p.get());
    let e: DerivedHandle<()> = node!(|d| {
        let _ = d.get();
    });
    // `w`'s body keeps `d` and `e` alive without anchoring them, and can hand out `d` again.
    let w: DerivedHandle<()> = node!(|go| {
        if *go.get() > 0 {
            *slot.lock().unwrap() = Some(d.accessor());
        }
        let _ = e.get();
    })
    .scoped();
    lithia::flush().await;
    drop((e, d, p)); // `d` and `e` have ended
    go.set(1); // `d` has a handle again
    lithia::flush().await;
    drop(w);
    assert_eq!(lithia::testing::live_nodes().await, base + 2, "`e` is freed; `d` is held, and what it read");
    assert_eq!(slot.lock().unwrap().take().map(|d: Accessor<u32>| *d.get()), Some(1));
    assert_eq!(lithia::testing::live_nodes().await, base);
}
