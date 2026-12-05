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
    /// Each port's last change and the status last told, for a node with ports; children reading
    /// some of them share it.
    pub(crate) versions: Option<Arc<PortVersions>>,
    /// By parent index: the ports read of a parent with ports; one parent's inline.
    pub(crate) reads: Reads,
}

/// The ports a node reads of each parent, by parent index; one parent's kept inline.
pub(crate) type Reads = smallvec::SmallVec<[Option<Read>; 1]>;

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
    /// The box for a node with `versions` or `reads`, or none when it has neither.
    pub(crate) fn boxed(versions: Option<Arc<PortVersions>>, reads: Reads) -> Option<Box<Ports>> {
        (versions.is_some() || reads.iter().any(Option::is_some)).then(|| Box::new(Ports { versions, reads }))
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

/// A node's port record, sized by `S`: its value port count, the status its children were last told,
/// and the stamp of each port's last change, the value ports' then the reserved ones'.
pub(crate) struct Slots<S: ?Sized> {
    count: u8,
    told: Mutex<Told>,
    stamps: S,
}

/// The port record with its stamps unsized, so they share the `Arc`'s one allocation; a port never
/// changed holds `Stamp::NONE`.
pub(crate) type PortVersions = Slots<[Atomic<Stamp>]>;

/// The record built with `N` stamp slots, `N` at least the value port count plus two.
fn sized<const N: usize>(count: u8, told: Told) -> Arc<PortVersions> {
    let stamps: [Atomic<Stamp>; N] = std::array::from_fn(|_: usize| Atomic::new(Stamp::NONE));
    Arc::new(Slots { count, told: Mutex::new(told), stamps })
}

impl PortVersions {
    /// The record of a node with `count` value ports, told `Pending` if it starts `pending`.
    pub(crate) fn new(count: u8, pending: bool) -> Arc<PortVersions> {
        assert!(
            (1..=Port::VALUES).contains(&count),
            "lithia: a node has 1 to {} value ports, not {count}",
            Port::VALUES
        );
        let told: Told = Told { kind: if pending { Told::PENDING } else { Told::READY }, failure: None };
        // Built at the smallest of a few fixed sizes that holds every port, so it unsizes into one `Arc`.
        match usize::from(count) + 2 {
            0..=4 => sized::<4>(count, told),
            5..=8 => sized::<8>(count, told),
            9..=12 => sized::<12>(count, told),
            13..=16 => sized::<16>(count, told),
            17..=24 => sized::<24>(count, told),
            25..=32 => sized::<32>(count, told),
            33..=48 => sized::<48>(count, told),
            _ => sized::<64>(count, told),
        }
    }

    /// Every value port's bit.
    pub(crate) fn all(&self) -> PortSet {
        PortSet::values(self.count)
    }

    /// The slot of `port`'s stamp: a value port's own, the reserved ones' after them.
    fn slot(&self, port: Port) -> usize {
        if port.is_reserved() {
            usize::from(self.count) + usize::from(port.index() - Port::VALUES)
        } else {
            usize::from(port.index())
        }
    }

    /// The value and reserved ports among `ports` that this node has.
    fn known(&self, ports: PortSet) -> PortSet {
        ports.intersection(self.all().union(PortSet::RESERVED))
    }

    /// Records `stamp` as the last change of every port in `changed`, in time linear in their number.
    pub(crate) fn set(&self, changed: PortSet, stamp: Stamp) {
        for port in self.known(changed).iter() {
            self.stamps[self.slot(port)].store(stamp, Ordering::Release);
        }
    }

    /// The newest change among the ports in `reads`, or `Stamp::NONE`, in time linear in their number.
    pub(crate) fn newest(&self, reads: PortSet) -> Stamp {
        let mut newest: Stamp = Stamp::NONE;
        for port in self.known(reads).iter() {
            newest = newest.max(self.stamps[self.slot(port)].load(Ordering::Acquire));
        }
        newest
    }

    /// Records `now` as what the children are told; stamps the reserved ports it changes and returns
    /// the stamp, or none if nothing changed.
    pub(crate) fn tell(&self, now: Told) -> Stamp {
        let mut told: crate::sync::MutexGuard<'_, Told> = self.told.lock();
        let changed: PortSet = told.changed(&now);
        if changed.is_empty() {
            return Stamp::NONE;
        }
        let stamp: Stamp = crate::graph::ids::stamp();
        self.set(changed, stamp);
        *told = now;
        stamp
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_without_ports_pays_one_pointer() {
        // The header's field is one pointer; a parent read partially, three words in its child, one of
        // them kept inline in the child's box.
        assert_eq!(std::mem::size_of::<Option<Box<Ports>>>(), std::mem::size_of::<usize>());
        assert_eq!(std::mem::size_of::<Option<Read>>(), 3 * std::mem::size_of::<usize>());
    }

    #[test]
    fn port_records_hold_every_port_in_one_allocation() {
        for count in 1..=Port::VALUES {
            let versions: Arc<PortVersions> = PortVersions::new(count, false);
            assert!(versions.stamps.len() >= usize::from(count) + 2, "{count} ports");
            let stamp: Stamp = crate::graph::ids::stamp();
            versions.set(PortSet::values(count).union(PortSet::RESERVED), stamp);
            assert_eq!(versions.newest(Port::value(count - 1).into()), stamp);
            assert_eq!(versions.newest(Port::FAILURE.into()), stamp);
            // Slots past the last reserved port are never written.
            assert!(
                versions.stamps[usize::from(count) + 2..]
                    .iter()
                    .all(|slot: &Atomic<Stamp>| { slot.load(Ordering::Relaxed) == Stamp::NONE })
            );
        }
    }

    #[test]
    fn a_release_hands_a_reader_only_changes_of_its_ports() {
        let versions: Arc<PortVersions> = PortVersions::new(2, false);
        let read: Read = Read { mask: Port::value(1).into(), versions: versions.clone() };
        let ports: Ports = Ports { versions: None, reads: smallvec::smallvec![Some(read)] };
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
}
