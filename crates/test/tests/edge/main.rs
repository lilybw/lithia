// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! lithia's edge-case tests: one module per area, built as one test binary so it links once.

mod api;
mod async_bodies;
mod awaited_emits;
mod capture;
mod creation;
mod diagnostics;
mod disposal;
mod drops;
mod emits;
mod failures;
mod fields_as_outputs;
mod formatting;
mod generated;
mod inferred_async;
mod interop;
mod keyed;
mod keyed_outputs;
mod keyed_sources;
mod last_item;
mod lifetime;
mod loads;
mod loads_given_again;
mod loads_of_a_node_let_go_of;
mod node_field;
mod output_cells;
mod output_lifetime;
mod output_resilience;
mod outputs;
mod own_value;
mod propagation;
mod random;
mod returned_values;
mod runtime;
mod sub_nodes;
mod support;
mod two_forms;
mod values;
mod waiting_input;
mod waits_for_first_polls;
