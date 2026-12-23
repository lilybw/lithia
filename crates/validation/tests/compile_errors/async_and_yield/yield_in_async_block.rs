// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::{node, DerivedHandle, SourceHandle};

fn main() {
    let n: SourceHandle<u32> = node!(3);
    let _tick: DerivedHandle<u32> = node!(async |n| {
        let inner = async {
            yield *n.get();
        };
        inner.await;
    });
}
