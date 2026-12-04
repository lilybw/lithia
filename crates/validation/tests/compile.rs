// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AH and the dedicated compile errors of spec §4.6, checked with trybuild.

#[test]
fn compile_errors() {
    let cases: trybuild::TestCases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui/*.rs");
    cases.pass("tests/pass/*.rs");
}

/// rc.3's compile errors and forms (spec §3.7, §4.6), ahead of the code.
#[cfg(feature = "rc3")]
#[test]
fn compile_errors_rc3() {
    let cases: trybuild::TestCases = trybuild::TestCases::new();
    cases.compile_fail("tests/ui-rc3/*.rs");
    cases.pass("tests/pass-rc3/*.rs");
}
