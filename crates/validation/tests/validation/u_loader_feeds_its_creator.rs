// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case U: a loader feeds its creator (spec §7.4), through a source that is `.scoped()`, so that the two don't hold each
//! other (spec §10.1).

use std::time::Duration;

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_u_loader_feeds_its_creator() {
    let base: usize = lithia::testing::live_nodes().await;
    let id: SourceHandle<u32> = node!(1);
    let cache: SourceHandle<Option<String>> = node!(None, { equals: lithia::eq }).scoped();
    let view: DerivedHandle<(String, Option<DerivedHandle<()>>)> = node!(|id, cache| {
        let current: Option<String> = (*cache.get()).clone();
        let loader: Option<DerivedHandle<()>> = match current.as_ref() {
            Some(_) => None,
            None => Some(node!(async |id| {
                tokio::time::sleep(Duration::from_millis(10)).await;
                cache.set(Some(format!("user-{}", id.get())));
            })),
        };
        (current.unwrap_or_else(|| "loading".to_string()), loader)
    });
    lithia::testing::settled(&view).await;
    assert_eq!(view.get().0, "user-1"); // the loader's write reruns `view`: a creator is not in its child's writer set
    drop((id, cache, view));
    assert_eq!(lithia::testing::live_nodes().await, base); // `cache` went with its last handle
}
