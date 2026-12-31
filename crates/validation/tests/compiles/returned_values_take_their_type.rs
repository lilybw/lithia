// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A returned value takes its type from where it is wanted: through a constructor's coercion, from an `.await` that
//! leaves it open, and beside a `match` arm that never gives one (spec §3.6).
#![deny(warnings)]

use std::sync::Arc;

use lithia::{DerivedHandle, SourceHandle, node};

async fn load<T: Default>(_number: u32) -> T {
    T::default()
}

#[lithia::main]
async fn main() {
    let number: SourceHandle<u32> = node!(3);
    let written = node!(|number| -> Option<Arc<[u32]>> { Some(Arc::new([*number.get(), 2])) });
    let shared = node!(async |number| -> Option<Arc<[u32]>> { Some(Arc::new([*number.get(), 2])) });
    let loaded: DerivedHandle<u32> = node!(async |number| load(*number.get()).await);
    let arms = node!(async |number| match *number.get() {
        0 => std::future::pending().await,
        other => other,
    });
    let _ = (written, shared, loaded, arms);
}
