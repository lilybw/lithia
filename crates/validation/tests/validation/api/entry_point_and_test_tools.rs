// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! lithia::main and lithia::test, settled, live_nodes.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use lithia::{DerivedHandle, SourceHandle, node};

/// Case AF: `live_nodes` catches a value cycle (spec §10.1).
#[lithia::test]
async fn case_af_live_nodes_catch_a_value_cycle() {
    let base: usize = lithia::testing::live_nodes().await;
    {
        let _tmp: SourceHandle<i32> = node!(0);
    }
    assert_eq!(lithia::testing::live_nodes().await, base); // freed when its last handle dropped
    {
        let holder: SourceHandle<Option<DerivedHandle<bool>>> = node!(None);
        let child: DerivedHandle<bool> = node!(|holder| holder.get().is_some());
        holder.set(Some(child.clone())); // the holder's value holds its own subscriber (spec §10.1)
        lithia::flush().await;
    }
    assert_eq!(lithia::testing::live_nodes().await, base + 2); // the cycle leaked, and the count shows it
}

/// Case BW: `lithia::testing::settled` follows the subtree's writes (spec §11.3).
#[lithia::test]
async fn case_bw_settled_follows_writes() {
    let input: SourceHandle<u32> = node!(0);
    let mirror: SourceHandle<u32> = node!(0);
    let _writer: DerivedHandle<()> = node!(|input| mirror.set(*input.get()));
    let slow: DerivedHandle<u32> = node!(async |mirror| {
        let value: u32 = *mirror.get();
        tokio::time::sleep(Duration::from_millis(30)).await;
        value
    });
    lithia::testing::settled(&slow).await;
    input.set(5);
    lithia::testing::settled(&input).await; // `slow` is downstream of a node the writer writes
    assert_eq!(*slow.get(), 5);
}

/// The most runs of any of 100 nodes, each created, and its parents written, in one poll of the entry task,
/// which one batch delivers, so each runs once. Without the batch a multi-threaded runtime may run it between.
async fn most_runs_of_one_poll() -> usize {
    let mut most: usize = 0;
    for _ in 0..100 {
        let runs: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
        let a: SourceHandle<u32> = node!(0);
        let b: SourceHandle<u32> = node!(0);
        let sum: DerivedHandle<u32> = node!(|a, b| {
            runs.fetch_add(1, Ordering::SeqCst);
            *a.get() + *b.get()
        });
        a.set(1);
        b.set(2);
        lithia::flush().await;
        assert_eq!(*sum.get(), 3);
        most = most.max(runs.load(Ordering::SeqCst));
    }
    most
}

/// Case CK: `#[lithia::main]` and `#[lithia::test]` take tokio's attribute, and the entry task's writes of one poll
/// form one batch whatever runtime it starts; bare, they reach tokio through lithia, a test threaded (spec §3.5, §6.2).
#[lithia::test]
async fn case_ck_a_bare_test_runs_threaded() {
    let flavor: tokio::runtime::RuntimeFlavor = tokio::runtime::Handle::current().runtime_flavor();
    assert_eq!(flavor, tokio::runtime::RuntimeFlavor::MultiThread);
    assert_eq!(most_runs_of_one_poll().await, 1);
}

#[lithia::test(tokio::test)]
async fn case_ck_batches_on_tokio_tests_own_runtime() {
    let flavor: tokio::runtime::RuntimeFlavor = tokio::runtime::Handle::current().runtime_flavor();
    assert_eq!(flavor, tokio::runtime::RuntimeFlavor::CurrentThread);
    assert_eq!(most_runs_of_one_poll().await, 1);
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn case_ck_batches_on_a_multi_threaded_runtime() {
    assert_eq!(most_runs_of_one_poll().await, 1);
}

#[lithia::test(tokio::test(flavor = "current_thread", name = "lithia-entry"))]
async fn case_ck_batches_on_a_runtime_tokio_names() {
    assert_eq!(tokio::runtime::Handle::current().name(), Some("lithia-entry"));
    assert_eq!(most_runs_of_one_poll().await, 1);
}

#[lithia::main(tokio::main(worker_threads = 2, name = "lithia-main"))]
async fn named_main() -> (Option<String>, usize) {
    (tokio::runtime::Handle::current().name().map(str::to_owned), most_runs_of_one_poll().await)
}

#[test]
fn case_ck_main_batches_on_the_runtime_tokio_starts() {
    assert_eq!(named_main(), (Some("lithia-main".to_owned()), 1));
}

/// Here `tokio` is a module of the crate's own, as it is nothing in a crate that does not depend on tokio.
mod bare {
    use lithia::{SourceHandle, node};

    mod tokio {}

    #[lithia::test]
    async fn case_ck_a_bare_test_runs_on_tokio_through_lithia() {
        let flavor: ::tokio::runtime::RuntimeFlavor = ::tokio::runtime::Handle::current().runtime_flavor();
        assert_eq!(flavor, ::tokio::runtime::RuntimeFlavor::MultiThread);
        assert_eq!(super::most_runs_of_one_poll().await, 1);
    }

    #[lithia::main]
    async fn main() -> usize {
        let n: SourceHandle<u32> = node!(2);
        lithia::flush().await;
        assert_eq!(*n.get(), 2);
        super::most_runs_of_one_poll().await
    }

    #[test]
    fn case_ck_a_bare_main_runs_on_tokio_through_lithia() {
        assert_eq!(main(), 1);
    }
}
