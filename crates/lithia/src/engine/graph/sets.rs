// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Small sets used by the scheduler: writer sets and parent masks (spec §5, §7.4).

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

/// Releases parents still owe, as a bitmask over the node's parents: the first 64 inline, the rest and counts past
/// one, which few entries need, in one box made only for them.
#[derive(Clone, Debug, Default)]
pub(crate) struct OwedParentReleases {
    low: u64,
    rest: Option<Box<MaskRest>>,
}

/// A parent mask's words past the first 64 parents, and its counts past one.
#[derive(Clone, Debug, Default)]
struct MaskRest {
    high: Vec<u64>,
    /// (parent index, releases owed beyond the first): a parent framed again before it released.
    more: Vec<(usize, u32)>,
}

impl OwedParentReleases {
    pub(crate) fn new() -> OwedParentReleases {
        OwedParentReleases { low: 0, rest: None }
    }

    fn rest(&mut self) -> &mut MaskRest {
        self.rest.get_or_insert_with(Box::default)
    }

    fn more(&self) -> &[(usize, u32)] {
        self.rest.as_deref().map_or(&[], |rest: &MaskRest| &rest.more)
    }

    fn high(&self) -> &[u64] {
        self.rest.as_deref().map_or(&[], |rest: &MaskRest| &rest.high)
    }

    /// Parent `index` owes one more release.
    pub(crate) fn add(&mut self, index: usize) {
        if !self.get(index) {
            self.set(index);
            return;
        }
        let more: &mut Vec<(usize, u32)> = &mut self.rest().more;
        match more.iter_mut().find(|(at, _): &&mut (usize, u32)| *at == index) {
            Some((_, count)) => *count += 1,
            None => more.push((index, 1)),
        }
    }

    /// Parent `index` owes at least one release.
    pub(crate) fn ensure(&mut self, index: usize) {
        if !self.get(index) {
            self.set(index);
        }
    }

    /// Takes one release parent `index` owes; false if it owes none.
    pub(crate) fn take(&mut self, index: usize) -> bool {
        if !self.get(index) {
            return false;
        }
        match self.more().iter().position(|(at, _): &(usize, u32)| *at == index) {
            Some(at) => {
                let more: &mut Vec<(usize, u32)> = &mut self.rest().more;
                if more[at].1 > 1 {
                    more[at].1 -= 1;
                } else {
                    more.swap_remove(at);
                }
            }
            None => self.clear(index),
        }
        true
    }

    fn set(&mut self, index: usize) {
        if index < 64 {
            self.low |= 1u64 << index;
            return;
        }
        let word: usize = index / 64 - 1;
        let high: &mut Vec<u64> = &mut self.rest().high;
        if high.len() <= word {
            high.resize(word + 1, 0);
        }
        high[word] |= 1u64 << (index % 64);
    }

    fn clear(&mut self, index: usize) {
        if index < 64 {
            self.low &= !(1u64 << index);
        } else if let Some(bits) =
            self.rest.as_deref_mut().and_then(|rest: &mut MaskRest| rest.high.get_mut(index / 64 - 1))
        {
            *bits &= !(1u64 << (index % 64));
        }
    }

    pub(crate) fn get(&self, index: usize) -> bool {
        if index < 64 {
            return self.low & (1u64 << index) != 0;
        }
        self.high().get(index / 64 - 1).is_some_and(|bits: &u64| bits & (1u64 << (index % 64)) != 0)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.low == 0 && self.high().iter().all(|bits: &u64| *bits == 0)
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
    fn mask_grows_past_64() {
        let mut mask: OwedParentReleases = OwedParentReleases::new();
        assert!(mask.is_empty());
        mask.set(70);
        mask.set(1);
        assert!(mask.get(70) && mask.get(1) && !mask.get(2));
        mask.clear(70);
        mask.clear(1);
        assert!(mask.is_empty());
    }

    #[test]
    fn mask_word_edges() {
        let mut mask: OwedParentReleases = OwedParentReleases::new();
        for index in [0usize, 63, 64, 127, 128, 200] {
            assert!(!mask.get(index));
            mask.set(index);
            assert!(mask.get(index) && !mask.is_empty());
        }
        assert!(!mask.get(62) && !mask.get(65) && !mask.get(129) && !mask.get(500));
        assert!(mask.high().len() == 3);
        for index in [0usize, 63, 64, 127, 128] {
            mask.clear(index);
            assert!(!mask.get(index) && !mask.is_empty());
        }
        mask.clear(500);
        mask.clear(200);
        assert!(mask.is_empty());
        let mut fresh: OwedParentReleases = OwedParentReleases::new();
        fresh.set(5);
        assert!(fresh.rest.is_none());
    }

    #[test]
    fn mask_counts_repeated_releases() {
        let mut mask: OwedParentReleases = OwedParentReleases::new();
        assert!(!mask.take(3));
        mask.add(3);
        mask.add(3);
        mask.add(70);
        mask.ensure(70);
        mask.add(3);
        assert!(mask.take(3) && mask.take(3) && mask.get(3) && mask.more().is_empty());
        assert!(mask.take(3) && !mask.get(3) && !mask.take(3));
        assert!(mask.take(70) && mask.is_empty() && !mask.take(70));
    }

    #[test]
    fn mask_counts_each_parent_apart_and_ensure_owes_one() {
        let mut mask: OwedParentReleases = OwedParentReleases::new();
        for index in [3usize, 3, 5, 5] {
            mask.add(index);
        }
        assert!(mask.take(5) && mask.take(5) && !mask.take(5));
        assert!(mask.take(3) && mask.take(3) && !mask.take(3));
        mask.ensure(9);
        mask.ensure(9);
        assert!(mask.get(9) && mask.take(9) && !mask.take(9));
    }
}
