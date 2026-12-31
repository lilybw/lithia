// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A named type whose host-node's type is written is `Display` where its host-node's handle is, so a `Display` of
// the user's conflicts with it; one whose host-node holds `()` has none (spec §4.3).
use std::fmt;

use lithia::{SourceHandle, node};

lithia::types!();

fn make(n: &SourceHandle<u32>) -> Till {
    let n: SourceHandle<u32> = n.clone();
    let till: Till = node!(|n| -> u32 (pub coins: u32) { emit { coins: *n.get() }; *n.get() });
    till
}

impl fmt::Display for Till {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "till")
    }
}

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _ = make(&n);
}
