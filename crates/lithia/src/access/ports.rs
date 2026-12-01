// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Ports as crates built on lithia name them: one port of a node, and a set of them (spec §7.6).
//! Part of each access module's surface: a change here renames every one that uses it.

/// One port of a node: a value port by its index, or one of the two reserved ports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Port(u8);

impl Port {
    /// How many value ports a node may have at most; the indices above them are reserved.
    pub const VALUES: u8 = 62;

    /// The status a node's children were last told: ready, pending, failed or ghost.
    pub const STATUS: Port = Port(62);

    /// The failure a node's children were last told: on failing, on failing anew, on recovering.
    pub const FAILURE: Port = Port(63);

    /// The value port at `index`, which must be below `VALUES`.
    /// `const SUM: Port = Port::value(0);`
    pub const fn value(index: u8) -> Port {
        assert!(index < Port::VALUES, "lithia: a value port's index is below Port::VALUES");
        Port(index)
    }

    /// Its index: a value port's own, or the reserved ports' 62 and 63.
    pub const fn index(self) -> u8 {
        self.0
    }

    /// Whether it is one of the reserved ports.
    pub const fn is_reserved(self) -> bool {
        self.0 >= Port::VALUES
    }
}

/// A set of ports: those a node reads of a parent, or those in which a new value differs from the old.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PortSet(u64);

impl PortSet {
    /// No port.
    pub const EMPTY: PortSet = PortSet(0);

    /// Every value port, of a node with any number of them: what a dependency reads unless told otherwise.
    pub const VALUES: PortSet = PortSet::values(Port::VALUES);

    /// Both reserved ports.
    pub const RESERVED: PortSet = PortSet::EMPTY.with(Port::STATUS).with(Port::FAILURE);

    /// The value ports `0..count`, every value port of a node with `count` of them.
    /// `const ALL: PortSet = PortSet::values(3);`
    pub const fn values(count: u8) -> PortSet {
        assert!(count <= Port::VALUES, "lithia: a node has at most Port::VALUES value ports");
        PortSet(if count == 0 { 0 } else { u64::MAX >> (64 - count as u32) })
    }

    /// This set with `port` too.
    /// `const SUM_AND_STATUS: PortSet = PortSet::EMPTY.with(Port::value(0)).with(Port::STATUS);`
    pub const fn with(self, port: Port) -> PortSet {
        PortSet(self.0 | 1 << port.0)
    }

    /// The ports in either set.
    pub const fn union(self, other: PortSet) -> PortSet {
        PortSet(self.0 | other.0)
    }

    /// Whether `port` is in the set.
    pub const fn contains(self, port: Port) -> bool {
        self.0 & 1 << port.0 != 0
    }

    /// Whether the set has no port.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl From<Port> for PortSet {
    fn from(port: Port) -> PortSet {
        PortSet::EMPTY.with(port)
    }
}

impl PortSet {
    /// Every value and reserved port: what a comparator without ports reports for a changed value.
    pub(crate) const ALL: PortSet = PortSet(u64::MAX);

    /// The ports in both sets.
    pub(crate) const fn intersection(self, other: PortSet) -> PortSet {
        PortSet(self.0 & other.0)
    }

    /// Its ports, lowest index first, in time linear in their number.
    pub(crate) fn iter(self) -> impl Iterator<Item = Port> {
        let mut bits: u64 = self.0;
        std::iter::from_fn(move || -> Option<Port> {
            (bits != 0).then(|| {
                let index: u32 = bits.trailing_zeros();
                bits &= bits - 1;
                Port(index as u8)
            })
        })
    }
}
