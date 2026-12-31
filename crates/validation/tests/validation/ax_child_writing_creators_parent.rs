// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AX: a creator and a child that may write the creator's parent live on together (spec §10.1, §10.4).

use lithia::{SourceHandle, node};

fn reset(n: &SourceHandle<u32>) {
    n.set(0);
}

#[lithia::test]
async fn case_ax_a_child_writing_its_creators_parent() {
    let base: usize = lithia::testing::live_nodes().await;
    for disposed in [true, false] {
        let p: SourceHandle<u32> = node!(1);
        node!(|p| {
            let _ = p.get();
            node!(|p| {
                if *p.get() > 100 {
                    reset(p); // passed to a function: a possible write
                }
            });
        });
        lithia::flush().await;
        p.set(200);
        lithia::flush().await;
        assert_eq!((*p.get(), lithia::testing::live_nodes().await), (0, base + 3));
        if disposed {
            lithia::dispose(&p);
        }
        drop(p);
        assert_eq!(lithia::testing::live_nodes().await, if disposed { base } else { base + 3 });
    }
}
