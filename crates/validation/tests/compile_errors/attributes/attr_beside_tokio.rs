// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// tokio's attribute beside lithia's, below it and above it, where lithia's takes it inside (spec §3.5, §4.6).
#[lithia::test]
#[tokio::test(flavor = "multi_thread")]
async fn below() {}

#[tokio::main]
#[lithia::main]
async fn main() {}
