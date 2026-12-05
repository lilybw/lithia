// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Ports: named parts of one node's value, each with the stamp of its own last change (spec §7.6).

use crate::access::ports::{Port, PortSet};
use crate::graph::ids::{Atomic, Stamp};
use crate::status::Failure;
use crate::sync::Mutex;
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// A node's port versions and those it reads of its parents, boxed apart from its header so a node
/// with neither pays one pointer there.
pub(crate) struct Ports {
    /// Each port's last change, for a node with ports; children reading some of them share it.
    pub(crate) versions: Option<Arc<PortVersions>>,
    /// By parent index: the ports read of a parent with ports.
    pub(crate) reads: Box<[Option<Read>]>,
    /// For a node with ports: the status and failure its children were last told.
    pub(crate) told: Option<Mutex<Told>>,
}

/// A status as the reserved ports compare it: its kind, and the failure when failed.
pub(crate) struct Told {
    pub(crate) kind: u8,
    pub(crate) failure: Option<Arc<Failure>>,
}

impl Told {
    pub(crate) const READY: u8 = 0;
    pub(crate) const PENDING: u8 = 1;
    pub(crate) const FAILED: u8 = 2;
    pub(crate) const GHOST: u8 = 3;

    /// The reserved ports in which `now` differs from this, compared as `Arc`s for the failure.
    pub(crate) fn changed(&self, now: &Told) -> PortSet {
        let failure: bool = match (&self.failure, &now.failure) {
            (Some(was), Some(is)) => !Arc::ptr_eq(was, is),
            (was, is) => was.is_some() != is.is_some(),
        };
        let status: PortSet = if self.kind != now.kind { Port::STATUS.into() } else { PortSet::EMPTY };
        if failure { status.with(Port::FAILURE) } else { status }
    }
}

/// The ports a child reads of one parent, and that parent's versions.
pub(crate) struct Read {
    pub(crate) mask: PortSet,
    pub(crate) versions: Arc<PortVersions>,
}

impl Ports {
    /// The box for a node with `versions` or `reads`, or none when it has neither; `pending` if it
    /// starts pending.
    pub(crate) fn boxed(
        versions: Option<Arc<PortVersions>>,
        reads: Box<[Option<Read>]>,
        pending: bool,
    ) -> Option<Box<Ports>> {
        let kind: u8 = if pending { Told::PENDING } else { Told::READY };
        let told: Option<Mutex<Told>> =
            versions.as_ref().map(|_: &Arc<PortVersions>| Mutex::new(Told { kind, failure: None }));
        (versions.is_some() || reads.iter().any(Option::is_some)).then(|| Box::new(Ports { versions, reads, told }))
    }

    /// Records `now` as what the children are told; stamps the reserved ports it changes and returns
    /// the stamp, or none if nothing changed or the node has no ports.
    pub(crate) fn tell(&self, now: Told) -> Stamp {
        let (Some(versions), Some(told)) = (&self.versions, &self.told) else {
            return Stamp::NONE;
        };
        let mut told: crate::sync::MutexGuard<'_, Told> = told.lock();
        let changed: PortSet = told.changed(&now);
        if changed.is_empty() {
            return Stamp::NONE;
        }
        let stamp: Stamp = crate::graph::ids::stamp();
        versions.set(changed, stamp);
        *told = now;
        stamp
    }

    /// The change a release carrying `carry` from the parent at `index` hands this node, last run at
    /// `ran_at`: the newest change of the ports it reads there, capped at `carry`, or none if it saw it.
    #[inline(never)]
    pub(crate) fn stamp_for(&self, index: usize, carry: Stamp, ran_at: Stamp) -> Stamp {
        match self.reads.get(index).and_then(Option::as_ref) {
            Some(read) if carry.is_some() => {
                let newest: Stamp = read.versions.newest(read.mask);
                // Older than the release's change and seen: none of its ports changed for this node.
                if newest < carry && newest <= ran_at { Stamp::NONE } else { newest.min(carry) }
            }
            _ => carry,
        }
    }
}

/// The stamp of each port's last change, the value ports' then the reserved ones', then the newer of
/// the reserved ones'; a port never changed holds `Stamp::NONE`.
pub(crate) struct PortVersions(Box<[Atomic<Stamp>]>);

/// Slots after the value ports': the two reserved ports' and the newest told stamp.
const EXTRA: usize = 3;

impl PortVersions {
    pub(crate) fn new(count: u8) -> PortVersions {
        assert!(
            (1..=Port::VALUES).contains(&count),
            "lithia: a node has 1 to {} value ports, not {count}",
            Port::VALUES
        );
        PortVersions((0..usize::from(count) + EXTRA).map(|_: usize| Atomic::new(Stamp::NONE)).collect())
    }

    /// Every value port's bit.
    pub(crate) fn all(&self) -> PortSet {
        PortSet::values((self.0.len() - EXTRA) as u8)
    }

    /// The slot of `port`'s stamp: a value port's own, the reserved ones' after them.
    fn slot(&self, port: Port) -> usize {
        if port.is_reserved() {
            self.0.len() - EXTRA + usize::from(port.index() - Port::VALUES)
        } else {
            usize::from(port.index())
        }
    }

    /// The value and reserved ports among `ports` that this node has.
    fn known(&self, ports: PortSet) -> PortSet {
        ports.intersection(self.all().union(PortSet::RESERVED))
    }

    /// The newest told stamp's slot, the last.
    fn told(&self) -> &Atomic<Stamp> {
        &self.0[self.0.len() - 1]
    }

    /// Records `stamp` as the last change of every port in `changed`, in time linear in their number,
    /// and as the newest told stamp if it names a reserved port.
    pub(crate) fn set(&self, changed: PortSet, stamp: Stamp) {
        for port in self.known(changed).iter() {
            self.0[self.slot(port)].store(stamp, Ordering::Release);
        }
        // After the reserved ports' own; only `Ports::tell` names them, under its lock, so it only rises.
        if !changed.intersection(PortSet::RESERVED).is_empty() {
            self.told().store(stamp, Ordering::Release);
        }
    }

    /// The newest change among the ports in `reads`, or `Stamp::NONE`, in time linear in their number;
    /// a read of both reserved ports, an output's reader's, loads one told stamp for them (spec §7.6).
    pub(crate) fn newest(&self, reads: PortSet) -> Stamp {
        let known: PortSet = self.known(reads);
        let mut newest: Stamp = Stamp::NONE;
        for port in known.iter() {
            // The reserved ports come last, status first; tested only there, so a read of value ports
            // alone pays nothing for it.
            if port.is_reserved() && port == Port::STATUS && known.contains(Port::FAILURE) {
                return newest.max(self.told().load(Ordering::Acquire));
            }
            newest = newest.max(self.0[self.slot(port)].load(Ordering::Acquire));
        }
        newest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_without_ports_pays_one_pointer() {
        // The header's field is one pointer; a parent read partially, two words in its child.
        assert_eq!(std::mem::size_of::<Option<Box<Ports>>>(), std::mem::size_of::<usize>());
        assert_eq!(std::mem::size_of::<Option<Read>>(), 2 * std::mem::size_of::<usize>());
    }

    #[test]
    fn a_release_hands_a_reader_only_changes_of_its_ports() {
        let versions: Arc<PortVersions> = Arc::new(PortVersions::new(2));
        let read: Read = Read { mask: Port::value(1).into(), versions: versions.clone() };
        let ports: Ports = Ports { versions: None, reads: Box::new([Some(read)]), told: None };
        let (one, two, three): (Stamp, Stamp, Stamp) =
            (crate::graph::ids::stamp(), crate::graph::ids::stamp(), crate::graph::ids::stamp());
        versions.set(Port::value(1).into(), one);
        versions.set(Port::value(0).into(), two);
        // The second port's change at `one`, not yet seen: handed over, though the release carries `two`.
        assert_eq!(ports.stamp_for(0, two, Stamp::NONE), one);
        // Seen, and older than the release's change: nothing.
        assert_eq!(ports.stamp_for(0, two, one), Stamp::NONE);
        // A later change of the port read is capped at the release's own.
        versions.set(Port::value(1).into(), three);
        assert_eq!(ports.stamp_for(0, two, three), two);
        // A release carrying nothing hands nothing.
        assert_eq!(ports.stamp_for(0, Stamp::NONE, Stamp::NONE), Stamp::NONE);
    }

    #[test]
    fn a_reader_of_both_reserved_ports_takes_the_newest_told_stamp() {
        let versions: PortVersions = PortVersions::new(2);
        let output: PortSet = PortSet::from(Port::value(1)).union(PortSet::RESERVED);
        let (one, two, three, four): (Stamp, Stamp, Stamp, Stamp) = (
            crate::graph::ids::stamp(),
            crate::graph::ids::stamp(),
            crate::graph::ids::stamp(),
            crate::graph::ids::stamp(),
        );
        versions.set(Port::value(1).into(), one);
        assert_eq!(versions.newest(output), one);
        versions.set(Port::STATUS.into(), two);
        versions.set(Port::FAILURE.into(), three);
        assert_eq!(versions.newest(output), three);
        // One reserved port alone loads its own slot.
        assert_eq!(versions.newest(Port::STATUS.into()), two);
        // A value port newer than the told stamp, and one the read does not name.
        versions.set(Port::value(1).into(), four);
        assert_eq!(versions.newest(output), four);
        versions.set(Port::value(0).into(), crate::graph::ids::stamp());
        assert_eq!(versions.newest(output), four);
    }
}
