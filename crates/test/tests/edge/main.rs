// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! lithia's edge-case tests: one module per area, built as one test binary so it links once.

mod api;
mod async_bodies;
mod capture;
mod creation;
mod diagnostics;
mod drops;
mod emits;
mod formatting;
mod generated;
mod inferred_async;
mod interop;
mod keyed;
mod lifetime;
mod node_field;
mod output_cells;
mod outputs;
mod own_value;
mod propagation;
mod random;
mod runtime;
mod sub_nodes;
mod support;
mod values;
mod waiting_input;
