// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A load's code is given what its emits need; what else it names of the body's it borrows, unless it is `async move`.
use lithia::node;

fn main() {
    let _store = node!((a: u32, b: u32) {
        let seen: u32 = 1;
        emit { a: async { emit { b: 2 }; seen } };
    });
}
