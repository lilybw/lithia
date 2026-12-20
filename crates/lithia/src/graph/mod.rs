// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The node graph: identities and the clock, nodes, their scheduling state, writer sets and epochs.

/// The bytes a plain source node of `u64` asks the allocator for, one entry an allocation: its record and
/// its stamp record, each with its `Arc`'s counts, and its sub-node box. For lithia-bench's baselines.
#[doc(hidden)]
pub const NODE_ALLOCATIONS: &[usize] = {
    use std::alloc::Layout;
    const fn in_arc(value: Layout) -> usize {
        match Layout::new::<[usize; 2]>().extend(value) {
            Ok((inner, _)) => inner.pad_to_align().size(),
            Err(_) => panic!("an Arc's layout overflows"),
        }
    }
    &[
        in_arc(Layout::new::<node::Node<u64>>()),
        in_arc(Layout::new::<sub_nodes::Slots<[ids::Atomic<ids::Stamp>; 8]>>()),
        std::mem::size_of::<sub_nodes::SubNodes>(),
    ]
};

pub(crate) mod epoch;
pub(crate) mod header;
pub(crate) mod ids;
pub(crate) mod lineage;
pub(crate) mod node;
pub(crate) mod outputs;
pub(crate) mod sched;
pub(crate) mod sets;
pub(crate) mod sub_nodes;
