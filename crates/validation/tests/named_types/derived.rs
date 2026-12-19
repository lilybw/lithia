// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Types given derives by `types!(…)`, which put them on the structs of the views they name, nested ones too: a
//! derive for every view leaves out `Clone` and `Debug` where the views of handles have them, and the values'
//! view derives what its fields' types have, another module's values included.

use lithia::{SourceNode, node};

lithia::types!(#[derive(Clone, Debug)], Dto: #[derive(Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]);

/// A module whose values derive what the outer module's do, and one whose types derive nothing.
pub mod parts {
    use lithia::node;

    lithia::types!(Dto: #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]);

    /// A named sub-graph with a nested one.
    pub fn part(weight: u16) -> Part {
        let part: Part = node!(pub weight: u16 = weight, pub tag: node!(pub code: u8 = 7));
        part
    }

    /// A module whose types derive nothing.
    pub mod plain {
        use lithia::node;

        lithia::types!();

        /// A named sub-graph of no derive.
        pub fn bare() -> Bare {
            let bare: Bare = node!(pub b: u8 = 1);
            bare
        }

        /// A sub-graph with a field of a type that derives nothing, whose values derive nothing either.
        pub fn holder() -> Holder {
            let bare: Bare = bare();
            let holder: Holder = node!(pub a: u8 = 1, pub bare: bare);
            holder
        }
    }
}

/// A sub-graph of every role, a nested one, and a field of another module's type that derives alike.
pub fn order(n: &SourceNode<u32>) -> Order {
    let n: SourceNode<u32> = n.clone();
    let part: parts::Part = parts::part(3);
    let order: Order = node!(
        pub id: u32 = 1,
        pub total: u64 = |id| u64::from(*id.get()) * 10,
        pub seen: u32 = n.accessor(),
        pub size: node!(pub w: u8 = 2, pub h: u8 = 4),
        pub part: part,
    );
    order
}
