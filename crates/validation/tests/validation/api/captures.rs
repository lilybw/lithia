// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case AY: field paths classify the handles of a value captured whole (spec §4.2, §10.2).

use lithia::{SourceHandle, node};
use tokio::sync::mpsc;

use crate::common::bump;

#[derive(Clone)]
struct Themed {
    total: SourceHandle<u32>,
    theme: SourceHandle<String>,
    tx: mpsc::UnboundedSender<u32>,
}

impl Themed {
    fn notify(&self, value: u32) {
        let _ = self.tx.send(value);
    }

    fn precise(&self, count: &SourceHandle<u32>) {
        let count: SourceHandle<u32> = count.clone();
        node!(|count| {
            self.total.set(*count.get());
            println!("theme {}", self.theme.get());
        });
    }

    fn whole(&self, count: &SourceHandle<u32>) {
        let count: SourceHandle<u32> = count.clone();
        node!(|count| {
            self.total.set(*count.get());
            println!("theme {}", self.theme.get());
            self.notify(*count.get());
        });
    }

    fn bound(&self, count: &SourceHandle<u32>) {
        let count: SourceHandle<u32> = count.clone();
        let (total, theme, tx): (&SourceHandle<u32>, &SourceHandle<String>, &mpsc::UnboundedSender<u32>) =
            (&self.total, &self.theme, &self.tx);
        node!(|count| {
            total.set(*count.get());
            println!("theme {}", theme.get());
            notify(tx, *count.get()); // the body sees its captures by reference
        });
    }
}

fn notify(tx: &mpsc::UnboundedSender<u32>, value: u32) {
    let _ = tx.send(value);
}

/// Starts an effect on `count` from a panel, drops the panel, and counts what is left.
async fn panel_case(start: fn(&Themed, &SourceHandle<u32>), theme_kept: bool) {
    let (shown, styled): (SourceHandle<u32>, SourceHandle<u32>) = (node!(0), node!(0));
    let (tx, _rx): (mpsc::UnboundedSender<u32>, mpsc::UnboundedReceiver<u32>) = mpsc::unbounded_channel();
    let count: SourceHandle<u32> = node!(1); // global state
    let base: usize = lithia::testing::live_nodes().await;
    {
        let panel: Themed = Themed { total: node!(0), theme: node!("dark".to_string()), tx };
        start(&panel, &count);
        let (total, theme): (SourceHandle<u32>, SourceHandle<String>) = (panel.total.clone(), panel.theme.clone());
        node!(|total| shown.set(*total.get()));
        node!(|theme| {
            let _ = theme.get();
            styled.update(bump);
        });
        lithia::flush().await;
        assert_eq!(lithia::testing::live_nodes().await, base + 5);
    } // the panel drops
    // The effect keeps `total`, `theme` and `total`'s watcher; `theme`'s watcher only if it may write `theme`.
    assert_eq!(lithia::testing::live_nodes().await, base + 4 + usize::from(theme_kept));
    count.set(2);
    lithia::flush().await;
    assert_eq!(*shown.get(), 2, "`total`'s watcher lives as long as the effect");
    drop(count);
    assert_eq!(lithia::testing::live_nodes().await, base - 1);
}

// Field paths into `self` keep the capture precise.
#[lithia::test]
async fn case_ay_field_paths_are_precise() {
    panel_case(Themed::precise, false).await;
}

// A method call on `self` uses it whole, so every handle in it may be written.
#[lithia::test]
async fn case_ay_self_used_whole() {
    panel_case(Themed::whole, true).await;
}

// Fields bound before the `node!` keep it precise.
#[lithia::test]
async fn case_ay_fields_bound_before() {
    panel_case(Themed::bound, false).await;
}
