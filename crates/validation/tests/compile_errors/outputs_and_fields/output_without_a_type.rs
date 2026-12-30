// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// An output that its body never emits and that says no type, which may have been meant as a value and its options, and
// braces that may be meant as a body and are read as options (spec §3.7, §4.6).
use lithia::node;

fn main() {
    let n: u32 = 1;
    let a = node!(2u32);
    let _braces_after_a_value = node!(p: (n) {});
    let _a_body_that_emits_nothing = node!(p: (n) { n + 1 });
    let _derived = node!(|a| (out) {});
    let _two = node!(|a| (one, two) { emit { one: *a.get() }; });
    let _options_or_a_body = node!(p: |a| out { init });
    let _the_same_in_parentheses = node!(p: (n) { init }, q: 1u32);
    let _with_a_policy = node!((out { disposed: lithia::disposed::FAIL }) {});
    // Each of these says a type.
    let _typed = node!((out: u32) {});
    let _of_an_option = node!((out { init: 3u32 }) {});
}
