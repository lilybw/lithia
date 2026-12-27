// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A value that is `IntoFuture` is awaited by an emit where no type is written, though the handle's type is its own:
// `emit { node: (Request(1)) }` keeps it (spec §3.6).
use std::future::{IntoFuture, Ready, ready};

use lithia::{SourceHandle, node};

struct Request(u32);

impl IntoFuture for Request {
    type Output = u32;
    type IntoFuture = Ready<u32>;

    fn into_future(self) -> Ready<u32> {
        ready(self.0)
    }
}

fn main() {
    let _kept: SourceHandle<Request> = node!({ emit { node: (Request(1)) } });
    let _request: SourceHandle<Request> = node!({ emit { node: Request(1) } });
}
