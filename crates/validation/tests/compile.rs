// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Cases AH and CI, the dedicated compile errors of spec §4.6 and a stale access hash (spec §7.6, Access), checked
//! with trybuild: each program in `compile_errors/<domain>` fails with the `.stderr` beside it, and each in `compiles` builds.

#[test]
fn compile_errors() {
    let cases: trybuild::TestCases = trybuild::TestCases::new();
    cases.compile_fail("tests/compile_errors/*/*.rs");
    cases.pass("tests/compiles/*.rs");
}
