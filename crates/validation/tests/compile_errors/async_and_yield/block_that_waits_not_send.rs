// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A block whose emit in the middle waits goes on in the node's task, so what it holds across the wait is `Send`; one that
// waits for nothing may hold anything (spec §3.6, §11.1).
use std::rc::Rc;

use lithia::{SourceHandle, node};

async fn load() -> u32 {
    7
}

fn main() {
    let _at_once: SourceHandle<u32> = node!({
        let held: Rc<u32> = Rc::new(1);
        emit { node: *held };
        emit { node: *held + 1 };
    });
    let _waits: SourceHandle<u32> = node!({
        let held: Rc<u32> = Rc::new(1);
        emit { node: load() };
        emit { node: *held };
    });
}
