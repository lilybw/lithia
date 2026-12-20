// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The validation cases of spec §13, one module per case in `validation_cases/`, named for its letter and
//! subject; Cases AH and CI are in `compile.rs`. Every case runs under the test timeout of `.cargo/config.toml`.

#[path = "validation_cases/common.rs"]
mod common;

#[path = "validation_cases/a_nested_creation.rs"]
mod a_nested_creation;
#[path = "validation_cases/aa_spawn_blocking.rs"]
mod aa_spawn_blocking;
#[path = "validation_cases/ab_partial_resilience.rs"]
mod ab_partial_resilience;
#[path = "validation_cases/ac_ghost_with_surviving_child.rs"]
mod ac_ghost_with_surviving_child;
#[path = "validation_cases/ad_kept_ghosts_fail_no_child.rs"]
mod ad_kept_ghosts_fail_no_child;
#[path = "validation_cases/ae_panic_still_propagates_writes.rs"]
mod ae_panic_still_propagates_writes;
#[path = "validation_cases/af_live_nodes_catch_value_cycle.rs"]
mod af_live_nodes_catch_value_cycle;
#[path = "validation_cases/ag_graph_across_runtimes.rs"]
mod ag_graph_across_runtimes;
#[path = "validation_cases/ai_effect_needs_no_handle.rs"]
mod ai_effect_needs_no_handle;
#[path = "validation_cases/aj_writer_keeps_watchers_alive.rs"]
mod aj_writer_keeps_watchers_alive;
#[path = "validation_cases/ak_reader_keeps_nothing_alive.rs"]
mod ak_reader_keeps_nothing_alive;
#[path = "validation_cases/al_body_rebuilds_children.rs"]
mod al_body_rebuilds_children;
#[path = "validation_cases/am_stored_child_outlives_rerun.rs"]
mod am_stored_child_outlives_rerun;
#[path = "validation_cases/an_async_block_lives_by_handles.rs"]
mod an_async_block_lives_by_handles;
#[path = "validation_cases/ao_idle_old_child_never_reruns.rs"]
mod ao_idle_old_child_never_reruns;
#[path = "validation_cases/ap_captures_are_internal_handles.rs"]
mod ap_captures_are_internal_handles;
#[path = "validation_cases/aq_superseding_write_releases_creations.rs"]
mod aq_superseding_write_releases_creations;
#[path = "validation_cases/ar_creations_under_disposed_body.rs"]
mod ar_creations_under_disposed_body;
#[path = "validation_cases/as_move_bodies_take_internal_handles.rs"]
mod as_move_bodies_take_internal_handles;
#[path = "validation_cases/at_per_request_memos.rs"]
mod at_per_request_memos;
#[path = "validation_cases/au_effect_on_nothing_held_never_runs.rs"]
mod au_effect_on_nothing_held_never_runs;
#[path = "validation_cases/av_support_returns_through_sent_handle.rs"]
mod av_support_returns_through_sent_handle;
#[path = "validation_cases/aw_self_support.rs"]
mod aw_self_support;
#[path = "validation_cases/ax_child_writing_creators_parent.rs"]
mod ax_child_writing_creators_parent;
#[path = "validation_cases/ay_field_paths.rs"]
mod ay_field_paths;
#[path = "validation_cases/az_escaping_accessor_anchors_nothing.rs"]
mod az_escaping_accessor_anchors_nothing;
#[path = "validation_cases/b_diamond.rs"]
mod b_diamond;
#[path = "validation_cases/ba_scoped_child_lives_with_value.rs"]
mod ba_scoped_child_lives_with_value;
#[path = "validation_cases/bb_scoped_field.rs"]
mod bb_scoped_field;
#[path = "validation_cases/bc_both_kinds_of_source_alike.rs"]
mod bc_both_kinds_of_source_alike;
#[path = "validation_cases/bd_rows_keep_their_nodes.rs"]
mod bd_rows_keep_their_nodes;
#[path = "validation_cases/be_keyed_source_takes_new_values.rs"]
mod be_keyed_source_takes_new_values;
#[path = "validation_cases/bf_new_parents_make_new_node.rs"]
mod bf_new_parents_make_new_node;
#[path = "validation_cases/bg_duplicate_keys.rs"]
mod bg_duplicate_keys;
#[path = "validation_cases/bh_keyed_async_nodes.rs"]
mod bh_keyed_async_nodes;
#[path = "validation_cases/bi_superseded_run_hands_keyed_nodes_on.rs"]
mod bi_superseded_run_hands_keyed_nodes_on;
#[path = "validation_cases/bj_key_outside_a_body.rs"]
mod bj_key_outside_a_body;
#[path = "validation_cases/bk_captures_without_partial_eq.rs"]
mod bk_captures_without_partial_eq;
#[path = "validation_cases/bl_captures_by_reference.rs"]
mod bl_captures_by_reference;
#[path = "validation_cases/bm_computed_option_values.rs"]
mod bm_computed_option_values;
#[path = "validation_cases/bn_reclaim_shape_and_comparator.rs"]
mod bn_reclaim_shape_and_comparator;
#[path = "validation_cases/bo_new_children_of_ghosts.rs"]
mod bo_new_children_of_ghosts;
#[path = "validation_cases/bp_handle_moved_out_of_block.rs"]
mod bp_handle_moved_out_of_block;
#[path = "validation_cases/bq_anchor_returns.rs"]
mod bq_anchor_returns;
#[path = "validation_cases/br_creator_order.rs"]
mod br_creator_order;
#[path = "validation_cases/bs_progress_under_fast_input.rs"]
mod bs_progress_under_fast_input;
#[path = "validation_cases/bt_resilience_recovers_by_state.rs"]
mod bt_resilience_recovers_by_state;
#[path = "validation_cases/bu_cut_writer_reruns.rs"]
mod bu_cut_writer_reruns;
#[path = "validation_cases/bv_batches_whole.rs"]
mod bv_batches_whole;
#[path = "validation_cases/bw_settled_follows_writes.rs"]
mod bw_settled_follows_writes;
#[path = "validation_cases/bx_sub_node_readers.rs"]
mod bx_sub_node_readers;
#[path = "validation_cases/by_functions_and_futures_make_sources.rs"]
mod by_functions_and_futures_make_sources;
#[path = "validation_cases/bz_emit_changes_only_named_outputs.rs"]
mod bz_emit_changes_only_named_outputs;
#[path = "validation_cases/c_clamp_cycle.rs"]
mod c_clamp_cycle;
#[path = "validation_cases/ca_source_body_runs_at_creation.rs"]
mod ca_source_body_runs_at_creation;
#[path = "validation_cases/cb_output_write_never_stops_body.rs"]
mod cb_output_write_never_stops_body;
#[path = "validation_cases/cc_fields.rs"]
mod cc_fields;
#[path = "validation_cases/cd_output_dependencies.rs"]
mod cd_output_dependencies;
#[path = "validation_cases/ce_node_as_value.rs"]
mod ce_node_as_value;
#[path = "validation_cases/cf_named_output_with_body.rs"]
mod cf_named_output_with_body;
#[path = "validation_cases/cg_output_pending_until_emitted.rs"]
mod cg_output_pending_until_emitted;
#[path = "validation_cases/ch_any_number_of_outputs.rs"]
mod ch_any_number_of_outputs;
#[path = "validation_cases/ck_entry_takes_tokios_attribute.rs"]
mod ck_entry_takes_tokios_attribute;
#[path = "validation_cases/cl_state_and_error.rs"]
mod cl_state_and_error;
#[path = "validation_cases/d_optimistic_async.rs"]
mod d_optimistic_async;
#[path = "validation_cases/e_panic_and_resilience.rs"]
mod e_panic_and_resilience;
#[path = "validation_cases/f_ghosts_and_views.rs"]
mod f_ghosts_and_views;
#[path = "validation_cases/g_async_source.rs"]
mod g_async_source;
#[path = "validation_cases/h_cycle_sibling.rs"]
mod h_cycle_sibling;
#[path = "validation_cases/i_returned_memo.rs"]
mod i_returned_memo;
#[path = "validation_cases/j_effect_lives_while_parent_can_change.rs"]
mod j_effect_lives_while_parent_can_change;
#[path = "validation_cases/k_generator.rs"]
mod k_generator;
#[path = "validation_cases/l_yield_before_await.rs"]
mod l_yield_before_await;
#[path = "validation_cases/m_clamp_through_memo.rs"]
mod m_clamp_through_memo;
#[path = "validation_cases/n_created_mid_propagation.rs"]
mod n_created_mid_propagation;
#[path = "validation_cases/o_yield_nothing.rs"]
mod o_yield_nothing;
#[path = "validation_cases/p_unconditional_writeback.rs"]
mod p_unconditional_writeback;
#[path = "validation_cases/q_cut_scoped_to_its_item.rs"]
mod q_cut_scoped_to_its_item;
#[path = "validation_cases/r_equal_parent_stops_propagation.rs"]
mod r_equal_parent_stops_propagation;
#[path = "validation_cases/s_loop_through_creation.rs"]
mod s_loop_through_creation;
#[path = "validation_cases/t_cut_writer_releases_children.rs"]
mod t_cut_writer_releases_children;
#[path = "validation_cases/u_loader_feeds_its_creator.rs"]
mod u_loader_feeds_its_creator;
#[path = "validation_cases/v_reflow.rs"]
mod v_reflow;
#[path = "validation_cases/w_reflow_from_own_body.rs"]
mod w_reflow_from_own_body;
#[path = "validation_cases/x_defer_feeds_back.rs"]
mod x_defer_feeds_back;
#[path = "validation_cases/y_changes.rs"]
mod y_changes;
#[path = "validation_cases/z_modify.rs"]
mod z_modify;
