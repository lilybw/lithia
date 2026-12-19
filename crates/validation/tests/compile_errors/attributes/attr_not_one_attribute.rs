// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Arguments that are not one attribute (spec §3.5, §4.6).
#[lithia::test(tokio::test, tokio::test)]
async fn twice() {}

#[lithia::main(1 + 2)]
async fn main() {}
