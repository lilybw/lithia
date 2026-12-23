// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use lithia::{node, DerivedHandle, SourceHandle};

struct Token;

impl Token {
    fn id(&self) -> u32 {
        1
    }
}

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let token: Token = Token;
    let _uses: DerivedHandle<u32> = node!(|n| *n.get() + token.id());
}
