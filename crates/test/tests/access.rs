// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! lithion's access module, named for a hash of its surface's outline (spec §7.6, Access).

/// A crate naming a hash other than the current one fails to compile, with both hashes in the error.
#[test]
fn a_stale_hash_fails_to_compile() {
    let cases: trybuild::TestCases = trybuild::TestCases::new();
    cases.compile_fail("tests/access/*.rs");
}
