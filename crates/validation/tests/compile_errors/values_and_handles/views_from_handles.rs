// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A view converts only from a handle that grants it: a derived node gives no `Setter`, and a view
// is never turned back into a node (spec §3.3).
use lithia::{Accessor, DerivedHandle, Setter, SourceHandle, node};

fn main() {
    let count: SourceHandle<u32> = node!(3);
    let doubled: DerivedHandle<u32> = node!(|count| *count.get() * 2);
    let _writer: Setter<u32> = Setter::from(&doubled);
    let reader: Accessor<u32> = count.accessor();
    let _node: SourceHandle<u32> = SourceHandle::from(reader);
}
