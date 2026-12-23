// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Every form of `node!` takes `key`, as an expression or a closure naming variables in scope.
#![deny(warnings)]
use lithia::{node, DerivedHandle, SourceHandle};

#[derive(Clone, PartialEq)]
struct Row {
    id: u32,
    group: u8,
    title: String,
}

#[lithia::main]
async fn main() {
    let rows: SourceHandle<Vec<Row>> = node!(Vec::new());
    let tick: SourceHandle<u32> = node!(0);
    let user: (u8, u8) = (1, 2);
    let lists: DerivedHandle<Vec<(SourceHandle<String>, SourceHandle<String>, DerivedHandle<usize>, DerivedHandle<u32>, DerivedHandle<u32>)>> =
        node!(|rows| {
            rows.get()
                .iter()
                .map(|row: &Row| {
                    (
                        node!(row.title.clone(), { key: row.id }),
                        node!(async { row.title.clone() }, { key: |row, user| (row.id, row.group, user.0) }),
                        node!(|tick| row.title.len() + *tick.get() as usize, { key: row.id }),
                        node!(async |tick| *tick.get() + row.id, { key: (row.id, row.group) }),
                        node!(|tick| {
                            yield *tick.get();
                        }, { key: row.id }),
                    )
                })
                .collect::<Vec<_>>()
        });
    lithia::flush().await;
    let _ = lists.get();
}
