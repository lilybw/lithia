// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The compile errors of spec §4.6 that need lithia without a feature: each program in `compile_errors` fails with
//! the `.stderr` beside it.

#[test]
fn compile_errors() {
    trybuild::TestCases::new().compile_fail("tests/compile_errors/*.rs");
}
