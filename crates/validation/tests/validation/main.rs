// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The validation cases of spec §13, a file for each sub-domain of the validated behaviour, built as one test
//! binary; Cases AH and CI are in `compile.rs`. Every case runs under the test timeout of `.cargo/config.toml`.

mod common;
mod api {
    mod captures;
    mod chroma;
    mod declaring_nodes;
    mod emits;
    mod entry_point_and_test_tools;
    mod handles;
    mod outputs_and_fields;
}
mod propagation {
    mod async_runs;
    mod defer;
    mod equality;
    mod joins_and_order;
    mod nodes_with_creator;
    mod runtimes;
    mod write_cycles;
}
mod failure {
    mod node_states;
    mod resilience;
}
mod lifetime {
    mod disposal;
    mod keyed_nodes;
    mod made_by_a_body;
    mod scoped_nodes;
    mod support;
}
