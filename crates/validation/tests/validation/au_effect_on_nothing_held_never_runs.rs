// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AU: an effect whose parents nobody holds is freed before its first run, with the warning (spec §10.1, §12).

use std::time::Duration;

use lithia::{SourceHandle, node};

use crate::common::FIRST_RUN;

fn apply_once(cfg: u32, applied: &SourceHandle<u32>) -> u32 {
    let applied: SourceHandle<u32> = applied.clone();
    let c: SourceHandle<u32> = node!(cfg);
    let line: u32 = line!() + 1;
    node!(|c| applied.set(*c.get()));
    line
}

#[lithia::test]
async fn case_au_an_effect_on_nothing_held_never_runs() {
    let _ = lithia_test::events(); // collect from the start
    let applied: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let line: u32 = apply_once(7, &applied);
    lithia::flush().await;
    assert_eq!((*applied.get(), lithia::testing::live_nodes().await), (0, base));
    assert!(lithia_test::warned(file!(), FIRST_RUN, line, Duration::from_secs(2)).await);
}
