// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a body captures, and how its handles are counted.

use lithia::{DerivedHandle, SourceHandle, node};
use tokio::sync::{mpsc, oneshot};

use crate::common::bump;

#[derive(Clone)]
struct Panel {
    count: SourceHandle<u32>,
    total: SourceHandle<u32>,
}

impl Panel {
    fn watch(&self) {
        let count: SourceHandle<u32> = self.count.clone();
        node!(|count| self.total.set(*count.get()));
    }
}

fn watch_generic<R: lithia::Readable<Value = u32> + Clone + Send + Sync + 'static>(n: &R, seen: &SourceHandle<u32>) {
    let n: R = n.clone();
    let seen: SourceHandle<u32> = seen.clone();
    node!(|n| seen.set(*n.get()));
}

/// Case AP: captures through a `Vec`, `self` and a generic helper are internal handles (spec §4.2).
#[lithia::test]
async fn case_ap_captures_are_internal_handles() {
    let seen: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    {
        let items: Vec<SourceHandle<u32>> = vec![node!(1), node!(2)];
        let a: SourceHandle<u32> = node!(0);
        node!(|a| seen.set(*a.get() + items.iter().map(|item: &SourceHandle<u32>| *item.get()).sum::<u32>()));
        lithia::flush().await;
        assert_eq!((*seen.get(), lithia::testing::live_nodes().await), (3, base + 4));
    }
    assert_eq!(lithia::testing::live_nodes().await, base);
    {
        let panel: Panel = Panel { count: node!(7), total: node!(0) };
        panel.watch();
        lithia::flush().await;
        assert_eq!((*panel.total.get(), lithia::testing::live_nodes().await), (7, base + 3));
    }
    assert_eq!(lithia::testing::live_nodes().await, base);
    {
        let n: SourceHandle<u32> = node!(9);
        watch_generic(&n, &seen);
        watch_generic(&n.accessor(), &seen);
        lithia::flush().await;
        assert_eq!((*seen.get(), lithia::testing::live_nodes().await), (9, base + 3));
    }
    assert_eq!(lithia::testing::live_nodes().await, base);
}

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

/// Case AY: field paths classify the handles of a value captured whole (spec §4.2, §10.2).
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

/// Case BL: every body form sees its captures by reference; a `move` block owns what it moved in (spec §4.2).
#[lithia::test]
async fn case_bl_captures_by_reference() {
    let n: SourceHandle<u32> = node!(1);
    let offset: u32 = 10;
    let sync_body: DerivedHandle<u32> = node!(|n| *n.get() + *offset); // `offset` is a `&u32` here
    let async_body: DerivedHandle<u32> = node!(async |n| *n.get() + *offset); // and here
    let (tx, rx): (oneshot::Sender<u32>, oneshot::Receiver<u32>) = oneshot::channel();
    let _block: SourceHandle<()> = node!(async move {
        let _ = tx.send(offset); // runs once, so it owns what it moved in and can consume it
    });
    lithia::testing::settled(&n).await;
    assert_eq!((*sync_body.get(), *async_body.get(), rx.await.unwrap()), (11, 11, 10));
}
