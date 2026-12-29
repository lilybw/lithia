// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A source node's value stands in the node's block, so nothing in it leaves the function around `node!` (spec §3.1).
use lithia::{SourceHandle, node};

async fn load() -> Result<u32, std::fmt::Error> {
    Ok(7)
}

async fn leaves(found: Option<u32>) -> Result<(), std::fmt::Error> {
    let _question: SourceHandle<u32> = node!(load().await?);
    let _returns: SourceHandle<u32> = node!(match found {
        Some(found) => found,
        None => return Ok(()),
    });
    let _own_loop: SourceHandle<u32> = node!(loop {
        break 1;
    });
    let _own_block: SourceHandle<u32> = node!('own: { break 'own 1 });
    'around: {
        let _breaks: SourceHandle<u32> = node!('own: { if found.is_none() { break 'around } else { break 'own 1 } });
    }
    let value: u32 = load().await?;
    let _before: SourceHandle<u32> = node!(value);
    Ok(())
}

fn main() {
    drop(leaves(None));
}
