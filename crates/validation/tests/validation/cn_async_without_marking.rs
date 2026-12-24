// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CN: a derived body is async without being marked: one that awaits, one that is an async block and one whose
//! value is a future run as `async |…|` bodies do, and a future in parentheses is kept as the value (spec §3.1, §8).

use std::future::Future;
use std::sync::Arc;

use lithia::{DerivedHandle, SourceHandle, State, node};
use tokio::sync::Notify;

/// The profile of the user `id` names, once `gate` lets the fetch through.
fn fetch_profile(gate: Arc<Notify>, id: u32, region: &str) -> impl Future<Output = String> + Send + 'static {
    let region: String = region.to_owned();
    async move {
        gate.notified().await;
        format!("{id}@{region}")
    }
}

#[lithia::test]
async fn case_cn_async_without_marking() {
    let gate: Arc<Notify> = Arc::new(Notify::new());
    let user: SourceHandle<u32> = node!(7);
    let region: SourceHandle<&'static str> = node!("eu");
    // The same fetch, written four ways: three are async bodies, and the parenthesized one holds the future.
    let marked: DerivedHandle<String> =
        node!(async |user, region| { fetch_profile(gate.clone(), *user.get(), *region.get()).await });
    let awaits: DerivedHandle<String> =
        node!(|user, region| fetch_profile(gate.clone(), *user.get(), *region.get()).await);
    let returns: DerivedHandle<String> =
        node!(|user, region| fetch_profile(gate.clone(), *user.get(), *region.get()), { init: "guest".into() });
    let block: DerivedHandle<String> = node!(|user, region| async move { format!("{}@{}", user.get(), region.get()) });
    let kept: DerivedHandle<std::future::Ready<u32>> =
        node!(|user| (std::future::ready(*user.get())), { init: std::future::ready(0) });
    lithia::flush().await;
    for pending in [&marked, &awaits, &returns] {
        assert!(pending.node.state().get() == State::Pending, "an async body is pending while it waits");
    }
    assert_eq!(returns.get().as_str(), "guest", "pending with `init`");
    assert!(kept.node.state().get() == State::Ready, "a kept future is a ready value");
    assert_eq!((*kept.get()).clone().await, 7);
    gate.notify_waiters(); // each fetch is waiting: `flush` returned once every run had suspended
    for done in [&marked, &awaits, &returns, &block] {
        lithia::testing::settled(done).await;
        assert_eq!(done.get().as_str(), "7@eu");
        assert!(done.node.state().get() == State::Ready);
    }
}
