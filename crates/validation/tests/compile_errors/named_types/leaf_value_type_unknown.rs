// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A leaf its `let` names is its handle's type, of the value's type its `node!` says: a number without a
// suffix, a closure or an async block with no type written, a binding that says nothing and a call's
// result say none, and each is an error at the value naming the fix (spec §4.3, §4.6).
use lithia::{SourceHandle, node};

lithia::types!();

fn make() -> u32 {
    3
}

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let number: Number = node!(5);
    let negative: Negative = node!(-2.5);
    let closure: Closure = node!(|n| *n.get() + 1);
    let fetched: Fetched = node!(async { 7u8 });
    let made = make();
    let bound: Bound = node!(made);
    let called: Called = node!(make());
    let _ = (number, negative, closure, fetched, bound, called);
}
