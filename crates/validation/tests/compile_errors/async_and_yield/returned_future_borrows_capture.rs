// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

use std::sync::Arc;

use lithia::{node, DerivedHandle, SourceHandle};

struct Client;

impl Client {
    async fn fetch(&self, id: u32) -> u32 {
        id
    }
}

fn main() {
    let client: Arc<Client> = Arc::new(Client);
    let id: SourceHandle<u32> = node!(1);
    // A future the body returns outlives the run's call of it, so it cannot borrow what the body captures.
    let _user: DerivedHandle<u32> = node!(|id| client.fetch(*id.get()));
}
