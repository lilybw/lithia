// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case P: unconditional write-back through a memo stops (spec §7.2, §7.4).

use lithia::{DerivedHandle, SourceHandle, node};

#[lithia::test]
async fn case_p_unconditional_writeback() {
    let x: SourceHandle<i32> = node!(0);
    let doubled: DerivedHandle<i32> = node!(|x| *x.get() * 2);
    let _back: DerivedHandle<()> = node!(|doubled| x.set(*doubled.get() / 2 + 1));
    x.set(5);
    lithia::flush().await; // returns: the writer check applies at every step
    assert_eq!((*x.get(), *doubled.get()), (6, 12));
}
