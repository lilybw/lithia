// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Lifetimes (spec §10): effects held by their handles or by support, the sweep that lets go of a
//! hub's effects when its last handle drops, last-handle drops on supported nodes, and freeing.

use super::graphs::copy;
use super::{Node, source};
use lithia::{DerivedNode, SourceNode, node};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// An effect reading `hub`: its handle anchors it, and without one support holds it while `hub` lives.
pub fn watcher(hub: &SourceNode<u64>) -> DerivedNode<()> {
    node!(|hub| {
        let _ = hub.get();
    })
}

/// `count` effects reading `hub`, with their handles.
pub fn watchers(hub: &SourceNode<u64>, count: u64) -> Vec<DerivedNode<()>> {
    (0..count).map(|_: u64| watcher(hub)).collect()
}

/// `count` effects reading `hub`, and `keep` if given, whose handles are dropped at once, so support
/// holds them: a sweep of `hub` lets go of them, unless an anchored `keep` holds them.
pub fn supported(hub: &SourceNode<u64>, keep: Option<&SourceNode<u64>>, count: u64) {
    match keep {
        Some(keep) => {
            for _ in 0..count {
                node!(|hub, keep| {
                    let _ = (hub.get(), keep.get());
                });
            }
        }
        None => {
            for _ in 0..count {
                watcher(hub);
            }
        }
    }
}

/// `count` sources holding `0..count`, which link to nothing; dropping them frees them.
pub fn sources(count: u64) -> Vec<SourceNode<u64>> {
    (0..count).map(source).collect()
}

/// The mean time, per body, of `drops` last-handle drops on a node support still holds, from `bodies`
/// bodies at once: `helper(&x.accessor())`, a sweep that ends at once.
pub async fn last_handle_drops(bodies: usize, drops: u64) -> Duration {
    let total: Arc<AtomicU64> = Arc::new(AtomicU64::new(0));
    let mut triggers: Vec<SourceNode<u64>> = Vec::new();
    let mut sources: Vec<SourceNode<u64>> = Vec::new();
    for _ in 0..bodies {
        let s: SourceNode<u64> = source(1);
        let m: Node = copy(&s);
        let trigger: SourceNode<u64> = source(0);
        let total: Arc<AtomicU64> = total.clone();
        node!(|trigger| {
            if *trigger.get() > 0 {
                let start: Instant = Instant::now();
                for _ in 0..*drops {
                    drop(m.accessor()); // anchors `m` and lets go: a sweep that ends at once
                }
                total.fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
            }
        });
        drop(m);
        sources.push(s);
        triggers.push(trigger);
    }
    lithia::flush().await;
    for trigger in &triggers {
        trigger.set(1);
    }
    lithia::flush().await;
    Duration::from_nanos(total.load(Ordering::Relaxed) / bodies as u64)
}

/// How the hubs of [`hubs`] are dropped.
#[derive(Clone, Copy, PartialEq)]
pub enum Drops {
    /// All at once.
    Together,
    /// One at a time, so no two sweeps overlap.
    Turns,
}

/// Each of `tasks` lithia tasks creates `watchers` effects on a hub of its own, reading an anchored source
/// too if `kept`, then drops its hub as `drops` says: each task's creation time and its hub's drop time.
pub async fn hubs(tasks: usize, watchers: u64, kept: bool, drops: Drops) -> (Vec<Duration>, Vec<Duration>) {
    let barrier: Arc<tokio::sync::Barrier> = Arc::new(tokio::sync::Barrier::new(tasks));
    let turns: Arc<tokio::sync::Mutex<()>> = Arc::new(tokio::sync::Mutex::new(()));
    let times: Arc<Mutex<Vec<(Duration, Duration)>>> = Arc::new(Mutex::new(Vec::new()));
    let handles: Vec<lithia::JoinHandle<()>> = (0..tasks)
        .map(|_: usize| -> lithia::JoinHandle<()> {
            let barrier: Arc<tokio::sync::Barrier> = barrier.clone();
            let turns: Arc<tokio::sync::Mutex<()>> = turns.clone();
            let times: Arc<Mutex<Vec<(Duration, Duration)>>> = times.clone();
            lithia::spawn(async move {
                let hub: SourceNode<u64> = source(0);
                let keep: SourceNode<u64> = source(0);
                barrier.wait().await;
                let start: Instant = Instant::now();
                supported(&hub, kept.then_some(&keep), watchers);
                let create: Duration = start.elapsed();
                lithia::flush().await;
                barrier.wait().await;
                let turn: Option<tokio::sync::MutexGuard<'_, ()>> =
                    if drops == Drops::Turns { Some(turns.lock().await) } else { None };
                let start: Instant = Instant::now();
                drop(hub);
                let sweep: Duration = start.elapsed();
                drop(turn);
                times.lock().unwrap().push((create, sweep));
                barrier.wait().await;
                drop(keep); // the kept effects go now, unmeasured
                lithia::flush().await;
            })
        })
        .collect();
    for handle in handles {
        handle.await.unwrap();
    }
    let times: Vec<(Duration, Duration)> = times.lock().unwrap().clone();
    (
        times.iter().map(|(c, _): &(Duration, Duration)| *c).collect(),
        times.iter().map(|(_, s): &(Duration, Duration)| *s).collect(),
    )
}

/// `cycles` times: a hub and 10 effects support holds on it created, flushed, and the hub dropped,
/// which sweeps and frees them.
pub async fn churn(cycles: u64) {
    for _ in 0..cycles {
        let hub: SourceNode<u64> = source(0);
        supported(&hub, None, 10);
        lithia::flush().await;
        drop(hub);
    }
}
