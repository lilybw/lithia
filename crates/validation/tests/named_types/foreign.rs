// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A field that holds a named type of another module of the file, by its path: given by name, or written at the
//! field; it holds that type in the outer type's kind, as a nested type is held.

use lithia::node;

lithia::types!();

/// A module whose `types!()` defines the types the fields below hold.
pub mod other {
    use lithia::node;

    lithia::types!();

    /// A named sub-graph of this module.
    pub fn make(a: u8) -> Elsewhere {
        let made: Elsewhere = node!(pub a: u8 = a);
        made
    }

    /// A named leaf of this module.
    pub fn level() -> Level {
        let level: Level = node!(3u16);
        level
    }
}

/// Fields given another module's named types: by a binding of its path, and written at the field.
pub fn holds() -> Holds {
    let made: other::Elsewhere = other::make(1);
    let written: other::Elsewhere = other::make(2);
    let level: other::Level = other::level();
    let holds: Holds =
        node!(pub m: made, pub w: other::Elsewhere = written, pub l: level, pub k: other::Level = other::level());
    holds
}

/// A module that reaches the types by `super::`.
pub mod inner {
    use lithia::node;

    lithia::types!();

    /// A field given a named type of a sibling module.
    pub fn up() -> Up {
        let made: super::other::Elsewhere = super::other::make(4);
        let up: Up = node!(pub m: made);
        up
    }
}
