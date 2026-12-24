// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// What an output list or an `emit` may not hold, one error per invocation (spec §3.7, §4.6).
use lithia::{SourceHandle, node};

fn main() {
    let n: SourceHandle<u32> = node!(1);
    let _twice = node!(a: 1u32, a: 2u32);
    let _option = node!(|n| (low { bogus: 1 }) {
        emit { low: *n.get() };
    });
    let _name = node!(|n| (1) {
        emit { low: *n.get() };
    });
    let _rest = node!(|n| (low) {
        emit { low: *n.get(), ..todo!() };
    });
    let _member = node!(|n| (low) {
        emit { 0: *n.get() };
    });
}
