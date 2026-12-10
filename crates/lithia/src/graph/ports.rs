// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Ports: named parts of one node's value, each with the stamp of its own last change (spec §7.6).

use crate::access::ports::{Port, PortSet};
use crate::graph::ids::{Atomic, Stamp};
use crate::graph::outputs::Outputs;
use crate::status::Failure;
use crate::sync::{AtomicU32, Mutex};
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// A node's port versions and those it reads of its parents, and a host-node's outputs, boxed apart
/// from its header so a node with none of them pays one pointer there.
pub(crate) struct Ports {
    /// Each port's last change and the status last told, for a node with ports; children reading
    /// some of them share it.
    pub(crate) versions: Option<Arc<PortVersions>>,
    /// By parent index: the ports read of a parent with ports; one parent's inline.
    pub(crate) reads: Reads,
    /// A host-node's outputs, ports 1 and up of its value; empty for any other node (spec §3.7, §7.6).
    pub(crate) outputs: Outputs,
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
    /// The box for a node with `versions`, `reads` or `outputs`, or none when it has none of them.
    pub(crate) fn boxed(versions: Option<Arc<PortVersions>>, reads: Reads, outputs: Outputs) -> Option<Box<Ports>> {
        (versions.is_some() || reads.iter().any(Option::is_some) || !outputs.is_empty())
            .then(|| Box::new(Ports { versions, reads, outputs }))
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
/// and the stamp of each port's last change, the value ports' then the reserved ones', then the node's
/// version (spec §7.6) and the newest told stamp.
pub(crate) struct Slots<S: ?Sized> {
    count: u8,
    /// The kind in `told`, readable without its lock; written under it whenever `told` changes.
    told_kind: AtomicU32,
    told: Mutex<Told>,
    stamps: S,
}

/// The port record with its stamps unsized, so they share the `Arc`'s one allocation; a port never
/// changed holds `Stamp::NONE`.
pub(crate) type PortVersions = Slots<[Atomic<Stamp>]>;

/// Slots after the value ports': the two reserved ports', the version's and the newest told stamp's.
const EXTRA: usize = 4;

/// The record built with `N` stamp slots, `N` at least the value port count plus `EXTRA`.
fn sized<const N: usize>(count: u8, told: Told) -> Arc<PortVersions> {
    let stamps: [Atomic<Stamp>; N] = std::array::from_fn(|_: usize| Atomic::new(Stamp::NONE));
    Arc::new(Slots { count, told_kind: AtomicU32::new(u32::from(told.kind)), told: Mutex::new(told), stamps })
}

/// The mask of a read of every value port and no reserved one, which tests the version alone: every
/// value port a node may have, so no mask a crate names for fewer of its ports equals it.
pub(crate) const WHOLE: PortSet = PortSet::VALUES;

impl PortVersions {
    /// The record of a node with `count` value ports, told `Pending` if it starts `pending`.
    pub(crate) fn new(count: u8, pending: bool) -> Arc<PortVersions> {
        assert!(
            (1..=Port::VALUES).contains(&count),
            "lithia: a node has 1 to {} value ports, not {count}",
            Port::VALUES
        );
        let told: Told = Told { kind: if pending { Told::PENDING } else { Told::READY }, failure: None };
        // Built at the smallest of a few fixed sizes that holds every slot, so it unsizes into one `Arc`.
        match usize::from(count) + EXTRA {
            0..=8 => sized::<8>(count, told),
            9..=12 => sized::<12>(count, told),
            13..=16 => sized::<16>(count, told),
            17..=24 => sized::<24>(count, told),
            25..=32 => sized::<32>(count, told),
            33..=48 => sized::<48>(count, told),
            _ => sized::<{ Port::VALUES as usize + EXTRA }>(count, told),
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

    /// The version's slot, after the reserved ports'.
    fn version(&self) -> &Atomic<Stamp> {
        &self.stamps[usize::from(self.count) + 2]
    }

    /// The newest told stamp's slot, after the version's.
    fn told(&self) -> &Atomic<Stamp> {
        &self.stamps[usize::from(self.count) + 3]
    }

    /// The value and reserved ports among `ports` that this node has.
    fn known(&self, ports: PortSet) -> PortSet {
        ports.intersection(self.all().union(PortSet::RESERVED))
    }

    /// Records `stamp` as the last change of every port in `changed`, in time linear in their number,
    /// as the version if it names a value port, and as the newest told stamp if it names a reserved one.
    pub(crate) fn set(&self, changed: PortSet, stamp: Stamp) {
        let known: PortSet = self.known(changed);
        for port in known.iter() {
            self.stamps[self.slot(port)].store(stamp, Ordering::Release);
        }
        // After the ports, as the header's version is (spec §11.4 step 5). Every change of a value port
        // comes here under the node's write lock with a stamp taken under it, so the slot only rises.
        if !known.intersection(PortSet::VALUES).is_empty() {
            self.version().store(stamp, Ordering::Release);
        }
        // After the reserved ports' own; only `tell` names them, under its lock, so it only rises.
        if !known.intersection(PortSet::RESERVED).is_empty() {
            self.told().store(stamp, Ordering::Release);
        }
    }

    /// The newest change among the ports in `reads`, or `Stamp::NONE`: a whole read's (`WHOLE`) from the
    /// version, both reserved ports' from the told stamp, any other port's from its own slot (spec §7.6).
    pub(crate) fn newest(&self, reads: PortSet) -> Stamp {
        if reads == WHOLE {
            return self.version().load(Ordering::Acquire);
        }
        let known: PortSet = self.known(reads);
        let mut newest: Stamp = Stamp::NONE;
        for port in known.iter() {
            // The reserved ports come last, status first; tested only there, so a read of value ports
            // alone pays nothing for it.
            if port.is_reserved() && port == Port::STATUS && known.contains(Port::FAILURE) {
                return newest.max(self.told().load(Ordering::Acquire));
            }
            newest = newest.max(self.stamps[self.slot(port)].load(Ordering::Acquire));
        }
        newest
    }

    /// Whether a status of kind `kind`, not failed, is what the children were last told, read without
    /// the lock: telling it would change nothing (spec §7.6).
    #[inline(always)]
    pub(crate) fn told_already(&self, kind: u8) -> bool {
        // A failure may change while the kind stays `FAILED`, so only the lock's compare can tell.
        kind != Told::FAILED && self.told_kind.load(Ordering::Acquire) == u32::from(kind)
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
        // Under the lock, so the copy changes only where a locked compare would see the change.
        self.told_kind.store(u32::from(now.kind), Ordering::Release);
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
            assert!(versions.stamps.len() >= usize::from(count) + EXTRA, "{count} ports");
            let stamp: Stamp = crate::graph::ids::stamp();
            versions.set(PortSet::values(count).union(PortSet::RESERVED), stamp);
            assert_eq!(versions.newest(Port::value(count - 1).into()), stamp);
            assert_eq!(versions.newest(Port::FAILURE.into()), stamp);
            assert_eq!(versions.newest(WHOLE), stamp);
            // Slots past the told stamp's are never written.
            assert!(
                versions.stamps[usize::from(count) + EXTRA..]
                    .iter()
                    .all(|slot: &Atomic<Stamp>| { slot.load(Ordering::Relaxed) == Stamp::NONE })
            );
        }
    }

    #[test]
    fn a_release_hands_a_reader_only_changes_of_its_ports() {
        let versions: Arc<PortVersions> = PortVersions::new(2, false);
        let read: Read = Read { mask: Port::value(1).into(), versions: versions.clone() };
        let ports: Ports = Ports { versions: None, reads: smallvec::smallvec![Some(read)], outputs: Box::new([]) };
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
    fn a_whole_reader_takes_the_newest_value_port_from_the_version() {
        let versions: Arc<PortVersions> = PortVersions::new(3, false);
        let all: PortSet = WHOLE;
        let (one, two, three): (Stamp, Stamp, Stamp) =
            (crate::graph::ids::stamp(), crate::graph::ids::stamp(), crate::graph::ids::stamp());
        versions.set(Port::value(2).into(), one);
        versions.set(Port::value(0).into(), two);
        assert_eq!(versions.newest(all), two);
        // A told status moves the reserved ports, not the version: a reader of the value sees no change.
        versions.set(PortSet::RESERVED, three);
        assert_eq!(versions.newest(all), two);
        assert_eq!(versions.newest(all.union(PortSet::RESERVED)), three);
        // Some of the ports: their own slots.
        assert_eq!(versions.newest(Port::value(2).into()), one);
        assert_eq!(versions.newest(Port::value(1).into()), Stamp::NONE);
    }

    #[test]
    fn a_reader_of_both_reserved_ports_takes_the_newest_told_stamp() {
        let versions: Arc<PortVersions> = PortVersions::new(2, false);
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
