// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A value that is awaited moves to its node's task, so it is `Send`; the body itself may hold anything (spec §3.6).
use std::rc::Rc;

use lithia::{SourceHandle, node};

async fn load() -> u32 {
    7
}

fn main() {
    let held: Rc<u32> = Rc::new(1);
    let _body: SourceHandle<u32> = node!({
        emit { node: *held };
        emit { node: load() };
        drop(held);
    });
    let owned: Rc<u32> = Rc::new(1);
    let _value: SourceHandle<u32> = node!({ emit { node: async move { *owned } } });
}
