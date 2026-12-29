// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The node graph: identities and the clock, nodes, their scheduling state, writer sets and propagation windows.

/// The bytes a plain source node of `u64` asks the allocator for, one entry an allocation: its record and
/// its stamp record, each with its `Arc`'s counts. For lithia-bench's baselines.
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
        in_arc(Layout::new::<
            node::Node<parts::chroma::Sync, parts::NoInputs, parts::NoOutputs, parts::NoBody<u64>, parts::NotKeyed>,
        >()),
        in_arc(Layout::new::<sub_nodes::StampRecord<[ids::AtomicBitsCell<ids::Stamp>; 4]>>()),
    ]
};

pub(crate) mod async_block;
pub(crate) mod chain;
pub(crate) mod fed_by_body;
pub(crate) mod flicker;
pub(crate) mod identity;
pub(crate) mod ids;
pub(crate) mod keyed;
pub(crate) mod landing;
pub(crate) mod lifetime;
pub(crate) mod lineage;
pub(crate) mod linked_fields;
pub(crate) mod load;
pub(crate) mod node;
pub(crate) mod outputs;
pub(crate) mod parts;
pub(crate) mod place;
pub(crate) mod propagation_window;
pub(crate) mod scheduling;
pub(crate) mod scope;
pub(crate) mod sets;
pub(crate) mod sub_nodes;
pub(crate) mod visible_state;

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;

    #[test]
    fn each_allocation_of_a_plain_source_node_holds_its_record_and_an_arcs_two_counts() {
        let counts: usize = 2 * std::mem::size_of::<usize>();
        let sizes: [usize; 2] = [
            std::mem::size_of::<
                node::Node<parts::chroma::Sync, parts::NoInputs, parts::NoOutputs, parts::NoBody<u64>, parts::NotKeyed>,
            >(),
            std::mem::size_of::<sub_nodes::StampRecord<[ids::AtomicBitsCell<ids::Stamp>; 4]>>(),
        ];
        assert_eq!(NODE_ALLOCATIONS.len(), 2);
        for (asked, size) in NODE_ALLOCATIONS.iter().zip(sizes) {
            assert!(*asked >= size + counts, "{asked} bytes cannot hold {size} and the counts");
            assert!(
                *asked < size + counts + std::mem::align_of::<usize>().max(64),
                "{asked} bytes is more than needed"
            );
        }
    }
}
