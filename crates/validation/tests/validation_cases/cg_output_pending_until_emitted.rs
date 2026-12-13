// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case CG: an output is pending with `init`, or its type's default, until first emitted a different value, unless a
//! top-level `emit` makes it never pending; outputs share their node's failure, emitted or not (spec §3.7).

use lithia::{SourceNode, Status, node};

#[lithia::test]
async fn case_cg_an_output_is_pending_until_first_emitted() {
    let n: SourceNode<u32> = node!(0);
    let g = node!(|n| (always, sometimes { init: 7u32 }, defaulted) {
        let v: u32 = *n.get();
        emit { always: v };
        if v > 1 {
            emit { sometimes: v, defaulted: v };
        }
        assert!(v != 5, "five");
    });
    lithia::flush().await;
    assert!(matches!(lithia::status(&g.always), Status::Ready));
    assert_eq!(*g.always.get(), 0);
    assert!(matches!(lithia::status(&g.sometimes), Status::Pending));
    assert_eq!((*g.sometimes.get(), *g.defaulted.get()), (7, 0));
    n.set(5); // the body panics: every output fails with it, emitted or not
    lithia::flush().await;
    for status in [lithia::status(&g.always), lithia::status(&g.sometimes), lithia::status(&g.defaulted)] {
        assert!(matches!(status, Status::Failed(_)));
    }
    n.set(7); // `sometimes` is emitted its init: equal, so still pending
    lithia::flush().await;
    assert!(matches!(lithia::status(&g.sometimes), Status::Pending));
    assert!(matches!(lithia::status(&g.defaulted), Status::Ready));
    n.set(2);
    lithia::flush().await;
    assert!(matches!(lithia::status(&g.sometimes), Status::Ready));
    assert_eq!((*g.sometimes.get(), *g.defaulted.get()), (2, 2));
}
