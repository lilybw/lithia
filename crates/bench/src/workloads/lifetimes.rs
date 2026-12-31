// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Lifetimes (spec §10): effects held by their handles or by support, letting go of a hub's effects
//! when its last handle drops, last-handle drops on supported nodes, and freeing.

use super::graphs::{Mesh, copy};
use super::{Handle, source};
use crate::cases::{self, Case, HUB, MESH, STORES};
use crate::measure::{self, Stats};
use lithia::{DerivedHandle, SourceHandle, node};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// An effect reading `hub`: its handle anchors it, and without one support holds it while `hub` lives.
pub fn watcher(hub: &SourceHandle<u64>) -> DerivedHandle<()> {
    node!(|hub| {
        let _ = hub.get();
    })
}

/// `count` effects reading `hub`, with their handles.
pub fn watchers(hub: &SourceHandle<u64>, count: u64) -> Vec<DerivedHandle<()>> {
    (0..count).map(|_: u64| watcher(hub)).collect()
}

/// `count` effects reading `hub`, and `keep` if given, whose handles are dropped at once, so support
/// holds them: dropping `hub` lets go of them, unless an anchored `keep` holds them.
pub fn supported(hub: &SourceHandle<u64>, keep: Option<&SourceHandle<u64>>, count: u64) {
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
pub fn sources(count: u64) -> Vec<SourceHandle<u64>> {
    (0..count).map(source).collect()
}

/// The mean time, per body, of `drops` last-handle drops on a node support still holds, from `bodies`
/// bodies at once: `helper(&x.accessor())`, a rise that visits `x` alone and a fall that settles nothing.
pub async fn last_handle_drops(bodies: usize, drops: u64) -> Duration {
    let total: Arc<AtomicU64> = Arc::new(AtomicU64::new(0));
    let mut triggers: Vec<SourceHandle<u64>> = Vec::new();
    let mut sources: Vec<SourceHandle<u64>> = Vec::new();
    for _ in 0..bodies {
        let s: SourceHandle<u64> = source(1);
        let m: Handle = copy(&s);
        let trigger: SourceHandle<u64> = source(0);
        let total: Arc<AtomicU64> = total.clone();
        node!(|trigger| {
            if *trigger.get() > 0 {
                let start: Instant = Instant::now();
                for _ in 0..*drops {
                    drop(m.accessor()); // anchors `m` and lets go: a rise and a fall that change nothing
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
    /// One at a time, so no two drops overlap.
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
                let hub: SourceHandle<u64> = source(0);
                let keep: SourceHandle<u64> = source(0);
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
                let dropped: Duration = start.elapsed();
                drop(turn);
                times.lock().unwrap().push((create, dropped));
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
/// which lets go of them and frees them.
pub async fn churn(cycles: u64) {
    for _ in 0..cycles {
        let hub: SourceHandle<u64> = source(0);
        supported(&hub, None, 10);
        lithia::flush().await;
        drop(hub);
    }
}

/// Case `write-loop`: 1 000 stores, each with a handle-less synchronizer on its `id` that writes its
/// `name` (a path, for even ones) or its `name` and `id` (a loop), read and then let go of.
pub async fn write_loop(case: &'static Case) -> Stats {
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        let mut stores = Vec::with_capacity(STORES as usize);
        for k in 0..STORES {
            let user = node!(id: i + k, name: 0u64, age: 0u64);
            if k % 2 == 0 {
                node!(|user.id| {
                    let id: u64 = *user.id.get();
                    user.name.set(cases::synced(id));
                });
            } else {
                // The server's id is the one asked for, so the write-back never happens; the edge is there.
                node!(|user.id| {
                    let id: u64 = *user.id.get();
                    let (server, name): (u64, u64) = (id, cases::synced(id));
                    if server != id {
                        user.id.set(server);
                    }
                    user.name.set(name);
                });
            }
            stores.push(user);
        }
        lithia::flush().await;
        let mut names: u64 = 0;
        for user in &stores {
            names += *user.name.get();
            lithia::dispose(&user.id); // a loop outlives its handles
        }
        names
    })
    .await
}

/// Case `hub-drop`: a hub and 10 000 handle-less watchers of it, run once, then let go of with the hub.
pub async fn hub_drop(case: &'static Case) -> Stats {
    let seen: Arc<AtomicU64> = Arc::new(AtomicU64::new(0));
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        let hub: SourceHandle<u64> = source(i);
        for _ in 0..HUB {
            let seen: Arc<AtomicU64> = seen.clone();
            node!(|hub| {
                seen.fetch_add(*hub.get(), Ordering::Relaxed);
            });
        }
        lithia::flush().await;
        drop(hub);
        seen.swap(0, Ordering::Relaxed)
    })
    .await
}

/// Case `create-writer`: `create`, with a store and its loop synchronizer alive beside it.
pub async fn create_writer(case: &'static Case) -> Stats {
    let user = node!(id: 0u64, name: 0u64, age: 0u64);
    node!(|user.id| {
        let id: u64 = *user.id.get();
        if id == u64::MAX {
            user.id.set(0);
        }
        user.name.set(cases::synced(id));
    });
    lithia::flush().await;
    let stats: Stats = super::creation::create(case).await;
    lithia::dispose(&user.id);
    stats
}

/// Case `mesh-create`: 16 sources bound to each other through captured `Vec`s, written once, read and dropped.
pub async fn mesh_create(case: &'static Case) -> Stats {
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        let mesh: Mesh = Mesh::new(MESH as usize);
        mesh.nodes[0].set(i);
        lithia::flush().await;
        mesh.nodes.iter().map(|node: &SourceHandle<u64>| *node.get()).sum()
    })
    .await
}
