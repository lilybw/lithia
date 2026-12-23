// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AE: a panicking body still propagates its writes (spec §6.2, §9.1).

use lithia::{DerivedHandle, SourceHandle, State, node};

#[lithia::test]
async fn case_ae_panic_still_propagates_writes() {
    let go: SourceHandle<bool> = node!(false);
    let log: SourceHandle<Vec<&'static str>> = node!(Vec::new());
    let faulty: DerivedHandle<()> = node!(|go| {
        if *go.get() {
            log.update(|v: &Vec<&'static str>| {
                let mut w: Vec<&'static str> = v.clone();
                w.push("before the panic");
                w
            });
            panic!("boom");
        }
    });
    let seen: SourceHandle<usize> = node!(0);
    let _reader: DerivedHandle<()> = node!(|log| seen.set(log.get().len()));
    lithia::flush().await;
    go.set(true);
    lithia::flush().await;
    assert_eq!(*seen.get(), 1); // the write before the panic propagated (spec §6.2)
    assert!(faulty.node.state().get() == State::Failed);
}
