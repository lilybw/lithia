// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// An async body that ends in a `loop` around `select!` takes its output from the arms that leave it, by `break`,
// `return` or `?`, and `()` where none can (spec §4.2).
#![deny(warnings)]

use lithia::{DerivedHandle, SourceHandle, node};

async fn halve(n: u32) -> Result<u32, String> {
    if n % 2 == 0 { Ok(n / 2) } else { Err(format!("{n} is odd")) }
}

/// Never called, as its node's body never ends: no arm leaves, so it holds `()`, which nothing else here says.
#[allow(dead_code)]
fn forever(start: &SourceHandle<u32>) {
    let forever = node!(async |start| loop {
        tokio::select! {
            _ = std::future::ready(*start.get()) => continue,
            _ = tokio::task::yield_now() => {}
        }
    });
    drop(forever);
}

#[lithia::main]
async fn main() {
    let start: SourceHandle<u32> = node!(4u32);
    let broken: DerivedHandle<u32> = node!(async |start| loop {
        tokio::select! {
            v = std::future::ready(*start.get()) => break v + 1,
            _ = tokio::task::yield_now() => {}
        }
    });
    let returned: DerivedHandle<u32> = node!(async |start| loop {
        tokio::select! {
            v = std::future::ready(*start.get()) => return v * 2,
            _ = tokio::task::yield_now() => continue,
        }
    });
    let tried: DerivedHandle<Result<u32, String>> = node!(async |start| loop {
        tokio::select! {
            v = halve(*start.get()) => {
                let half: u32 = v?;
                break Ok(half);
            }
            _ = tokio::task::yield_now() => {}
        }
    }, { init: Ok(0) });
    let (tx, mut rx): (tokio::sync::mpsc::UnboundedSender<u32>, tokio::sync::mpsc::UnboundedReceiver<u32>) =
        tokio::sync::mpsc::unbounded_channel();
    let received: SourceHandle<u32> = node!(async move {
        loop {
            tokio::select! {
                v = rx.recv() => break v.unwrap_or(0) + 1,
                _ = tokio::task::yield_now() => {}
            }
        }
    }, { init: 0u32 });
    tx.send(6).expect("the body receives");
    lithia::flush().await;
    assert_eq!((*broken.get(), *returned.get(), (*tried.get()).clone()), (5, 8, Ok(2)));
    let _: u32 = *received.get();
}
