// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A field written bare is read as `node!` reads its own input: sub-node paths, renames, plain parameters
//! and outputs, with a closure in parentheses stored as the value (spec §3.7).

use lithia::{DerivedHandle, node};

#[lithia::main]
async fn main() {
    let pair = node!(x: 12u32, y: 2u32);
    let bare = node!(
        x1: |pair.x| *pair.x.get() + 1,
        y2: |pair.y as why| *why.get() * 2,
        both: |x1, y2| *x1.get() + *y2.get(),
        split: |pair.x| (low, high) {
            emit { low: *pair.x.get() % 10, high: *pair.x.get() / 10 };
        },
        kept: (|n: u32| n + 1),
    );
    let x1: &DerivedHandle<u32> = &bare.x1;
    let both: &DerivedHandle<u32> = &bare.both;
    let low: &DerivedHandle<u32> = &bare.split.low;
    let _ = (x1, both, low, bare.kept.clone());
}

/// A rename may take any dependency's name, its own base's included (spec §3.7 rule 7).
#[allow(dead_code)]
async fn renames_take_any_name() {
    let pair = node!(x: 1u32, y: 2u32);
    let other = node!(z: 3u32);
    let same: DerivedHandle<u32> = node!(|pair.x as pair| *pair.get() + 1);
    let crossed: DerivedHandle<u32> = node!(|pair.y as other, other.z as pair| *other.get() + *pair.get());
    let _ = (same, crossed);
}

/// An output with no `Default` and no `init`, emitted at the top of a source body after macros that
/// never leave it, so the body is seen to emit it (spec §3.7 rule 5).
#[allow(dead_code)]
async fn emitted_after_macros_that_stay() {
    struct NoDefault(u32);
    let made = node!((a) {
        let _here: (u32, &str) = (line!(), module_path!());
        tracing::event!(tracing::Level::DEBUG, "making");
        let _span = tracing::debug_span!("made");
        emit { a: NoDefault(1) };
    });
    let _ = made;
}
