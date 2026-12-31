// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A field or an output named `node`, raw or not, in every form that declares one, which every handle reserves for
// its node (spec §3.3, §4.6).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _fields = node!(node: 1u32, w: 2u32);
    let _raw = node!(w: 2u32, r#node: 3u32);
    let _outputs = node!(|n| (low, node) { emit { low: *n.get(), node: 2 } });
    let _one = node!(|n| node { emit { node: *n.get() } });
    let _typed_one = node!(|n| pub node: u32 { emit { node: *n.get() } });
    let _after_host_type = node!(|n| -> u8 node { emit { node: *n.get() }; 0 });
    let _source = node!((low, node) { emit { low: 1u32, node: 2u32 } });
    let _async_source = node!((node: u32 { init: 0 }) async { emit { node: 1 } });
    let _nested = node!(w: 2u32, size: node!(h: 1u32, node: 3u32));
    let _field_outputs = node!(w: 2u32, split: |w| (low, node) { emit { low: *w.get(), node: 0u32 } });
}
