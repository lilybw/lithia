// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `cases.json`, which runners outside Rust read the cases, series, sizes and timing from, matches `cases.rs` and
//! `measure`: `LITHIA_CASES=overwrite cargo test -p lithia-bench --test cases_json` writes it anew.

use std::path::PathBuf;

#[test]
fn cases_json_says_what_the_cases_are() {
    let path: PathBuf = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("cases.json");
    let current: String = lithia_bench::harness::cases_json();
    if std::env::var("LITHIA_CASES").as_deref() == Ok("overwrite") {
        std::fs::write(&path, &current).expect("cases.json is writable");
        return;
    }
    let written: String = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        written == current,
        "{} is stale: the cases changed; run `LITHIA_CASES=overwrite cargo test -p lithia-bench --test cases_json`",
        path.display()
    );
}
