// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The validation cases of spec §13, one module per case, named for its letter and subject, built as one test
//! binary; Cases AH and CI are in `compile.rs`. Every case runs under the test timeout of `.cargo/config.toml`.

mod a_nested_creation;
mod aa_spawn_blocking;
mod ab_partial_resilience;
mod ac_ghost_with_surviving_child;
mod ad_kept_ghosts_fail_no_child;
mod ae_panic_still_propagates_writes;
mod af_live_nodes_catch_value_cycle;
mod ai_effect_needs_no_handle;
mod aj_writer_keeps_watchers_alive;
mod ak_reader_keeps_nothing_alive;
mod al_body_rebuilds_children;
mod an_async_block_runs_to_its_end;
mod ao_idle_old_child_never_reruns;
mod ap_captures_are_internal_handles;
mod aq_superseding_write_releases_creations;
mod as_move_bodies_take_internal_handles;
mod au_effect_on_nothing_held_runs_once;
mod av_support_returns_through_sent_handle;
mod ax_child_writing_creators_parent;
mod az_escaping_accessor_anchors_nothing;
mod b_diamond;
mod ba_scoped_child_lives_with_value;
mod bb_scoped_field;
mod bc_both_kinds_of_source_alike;
mod bd_rows_keep_their_nodes;
mod be_keyed_source_takes_new_values;
mod bf_new_parents_make_new_node;
mod bg_duplicate_keys;
mod bi_superseded_run_hands_keyed_nodes_on;
mod bj_key_outside_a_body;
mod bl_captures_by_reference;
mod bm_computed_option_values;
mod bn_reclaim_shape_and_comparator;
mod bo_new_children_of_ghosts;
mod bp_handle_moved_out_of_block;
mod bq_anchor_returns;
mod br_creator_order;
mod bu_cut_writer_reruns;
mod bw_settled_follows_writes;
mod bz_emit_changes_only_named_outputs;
mod c_clamp_cycle;
mod ca_source_body_runs_at_creation;
mod cb_output_write_never_stops_body;
mod cc_fields;
mod cd_output_dependencies;
mod ce_node_as_value;
mod cf_named_output_with_body;
mod cg_output_pending_until_emitted;
mod ch_any_number_of_outputs;
mod cn_async_without_marking;
mod co_keyed_reclaim_by_read_masks;
mod common;
mod cq_first_emit_moves_state;
mod cr_failure_kept_while_causes_stay;
mod cs_run_that_emits_nothing_is_a_filter;
mod cu_emit_carried_out_of_its_body;
mod d_optimistic_async;
mod e_panic_and_resilience;
mod f_ghosts_and_views;
mod g_async_source;
mod h_cycle_sibling;
mod i_returned_memo;
mod j_effect_lives_while_parent_can_change;
mod l_emit_before_await;
mod m_clamp_through_memo;
mod p_unconditional_writeback;
mod r_equal_parent_stops_propagation;
mod s_loop_through_creation;
mod t_cut_writer_releases_children;
mod u_loader_feeds_its_creator;
mod v_reflow;
mod w_reflow_from_own_body;
mod y_changes;
mod z_modify;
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
