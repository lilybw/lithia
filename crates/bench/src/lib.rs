// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! lithia's workloads and how they are measured, for the spec's benchmarks (§15), the comparison
//! harness, its runner and the profiling suite: `cargo bench -p lithia-bench`, `cargo run -p lithia-bench`.

pub mod cases;
pub mod cpus;
pub mod harness;
pub mod measure;
pub mod workloads;
