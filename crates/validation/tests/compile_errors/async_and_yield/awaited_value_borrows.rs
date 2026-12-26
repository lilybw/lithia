// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A value that is awaited outlives the body that emits it, so it owns what it uses and is `Send`; the body itself may
// borrow (spec §3.6).
use std::rc::Rc;

use lithia::{SourceHandle, node};

async fn length(of: &str) -> usize {
    of.len()
}

fn main() {
    let name: String = String::from("a");
    let held: Rc<u32> = Rc::new(1);
    let _there: SourceHandle<usize> = node!({ emit { node: name.len() + *held as usize } });
    let _borrows: SourceHandle<usize> = node!({ emit { node: length(&name) } });
    let _not_send: SourceHandle<u32> = node!({ emit { node: async move { *held } } });
}
