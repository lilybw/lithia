// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A call a `macro_rules!` writes stands at no call of its file, so its node path is the fallback's, which
// `Site::is_positional` tells; a call read from its file has a stable one (spec §3.4, §4.3).

use lithia::{SourceHandle, node};

macro_rules! written {
    () => {
        node!(1u32)
    };
}

#[lithia::main]
async fn main() {
    let read: SourceHandle<u32> = node!(2u32);
    let made: SourceHandle<u32> = written!();
    assert!(!read.node.site().is_positional(), "{}", read.node.site().path);
    assert!(made.node.site().is_positional(), "{}", made.node.site().path);
    assert!(made.node.site().path.starts_with(concat!(module_path!(), "@L")));
}
