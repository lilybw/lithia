// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Small sets used by the scheduler: writer sets and the releases parents owe (spec §5, §7.4).

use crate::engine::graph::ids::WriterId;

/// The writers on the chains that reached an entry or run; sorted and unique. Two are held inline, so the copies
/// each entry, release and served record takes allocate nothing on a chain with one writer or two.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WriterSet(smallvec::SmallVec<[WriterId; 2]>);

impl WriterSet {
    pub(crate) fn new() -> WriterSet {
        WriterSet(smallvec::SmallVec::new())
    }

    pub(crate) fn contains(&self, id: WriterId) -> bool {
        self.0.binary_search(&id).is_ok()
    }

    pub(crate) fn insert(&mut self, id: WriterId) {
        if let Err(at) = self.0.binary_search(&id) {
            self.0.insert(at, id);
        }
    }

    pub(crate) fn remove(&mut self, id: WriterId) {
        if let Ok(at) = self.0.binary_search(&id) {
            self.0.remove(at);
        }
    }

    pub(crate) fn union(&mut self, other: &WriterSet) {
        for id in &other.0 {
            self.insert(*id);
        }
    }

    /// This set plus `id`.
    pub(crate) fn with(&self, id: Option<WriterId>) -> WriterSet {
        let mut out: WriterSet = self.clone();
        if let Some(id) = id {
            out.insert(id);
        }
        out
    }

    /// This set minus `id`.
    pub(crate) fn without(&self, id: Option<WriterId>) -> WriterSet {
        let mut out: WriterSet = self.clone();
        if let Some(id) = id {
            out.remove(id);
        }
        out
    }
}

/// Releases parents still owe: a parent's index once for each, so twice where it was framed again before it released.
/// Two are held inline, so the entry of a node that owes no more at a time allocates nothing for them.
#[derive(Clone, Debug, Default)]
pub(crate) struct OwedParentReleases(smallvec::SmallVec<[usize; 2]>);

impl OwedParentReleases {
    pub(crate) fn new() -> OwedParentReleases {
        OwedParentReleases(smallvec::SmallVec::new())
    }

    /// Parent `index` owes one more release.
    pub(crate) fn add(&mut self, index: usize) {
        self.0.push(index);
    }

    /// Parent `index` owes at least one release.
    pub(crate) fn ensure(&mut self, index: usize) {
        if !self.0.contains(&index) {
            self.add(index);
        }
    }

    /// Takes one release parent `index` owes; false if it owes none.
    pub(crate) fn take(&mut self, index: usize) -> bool {
        let at: Option<usize> = self.0.iter().position(|owed: &usize| *owed == index);
        at.map(|at: usize| self.0.swap_remove(at)).is_some()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writer_set_ops() {
        let [one, two, three]: [WriterId; 3] = [1, 2, 3].map(WriterId::lineage);
        let mut set: WriterSet = WriterSet::new();
        set.insert(three);
        set.insert(one);
        set.insert(three);
        assert!(set.contains(one) && set.contains(three) && !set.contains(two));
        let with: WriterSet = set.with(Some(two));
        assert!(with.contains(two));
        assert!(!with.without(Some(two)).contains(two));
    }

    #[test]
    fn owed_releases_count_each_parent_apart_and_ensure_owes_one() {
        let mut owed: OwedParentReleases = OwedParentReleases::new();
        assert!(owed.is_empty() && !owed.take(3));
        for index in [3usize, 70, 3, 5] {
            owed.add(index);
        }
        owed.ensure(70);
        owed.ensure(9);
        owed.ensure(9);
        assert!(owed.take(3) && owed.take(3) && !owed.take(3));
        assert!(owed.take(70) && !owed.take(70));
        assert!(owed.take(5) && !owed.is_empty());
        assert!(owed.take(9) && !owed.take(9) && owed.is_empty());
    }
}
