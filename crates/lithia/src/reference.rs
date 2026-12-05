// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `Ref`: a node's value as a read returned it (spec §3.3).

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::sync::Arc;

use crate::word::{Word, from_bits};

/// A node's value as one read saw it: it derefs to the value, and later writes leave it as it is.
/// `let shared: Arc<u32> = count.get().into_arc();`
pub struct Ref<K> {
    repr: Repr<K>,
}

/// An `Arc`, or a word type's value itself with the `Arc` `as_arc` made for it, if asked (spec §6.1).
enum Repr<K> {
    Shared(Arc<K>),
    #[allow(clippy::disallowed_types)] // a read's own `Arc`, made on demand; no protocol state
    Word(Word, std::sync::OnceLock<Arc<K>>),
}

impl<K: 'static> Ref<K> {
    pub(crate) fn new(value: Arc<K>) -> Ref<K> {
        Ref { repr: Repr::Shared(value) }
    }

    #[inline]
    #[allow(clippy::disallowed_types)] // a read's own `Arc`, made on demand; no protocol state
    pub(crate) fn word(word: Word) -> Ref<K> {
        Ref { repr: Repr::Word(word, std::sync::OnceLock::new()) }
    }

    /// Whether a reader besides the cell and `this` holds the value's `Arc`; a word is never shared.
    pub(crate) fn shared(this: &Ref<K>) -> bool {
        match &this.repr {
            Repr::Shared(value) => Arc::strong_count(value) > 2,
            Repr::Word(..) => false,
        }
    }

    /// The `Arc` holding the value. A `Ref<K>` also converts with `into()` wherever an `Arc<K>` is wanted.
    /// `let shared: Arc<String> = name.get().into_arc();`
    pub fn into_arc(self) -> Arc<K> {
        match self.repr {
            Repr::Shared(value) => value,
            Repr::Word(word, made) => made.into_inner().unwrap_or_else(|| Arc::new(from_bits(word.bits()))),
        }
    }

    /// The `Arc` holding the value, borrowed; called as `Ref::as_arc(&r)`, so it hides no method of the value.
    pub fn as_arc(this: &Ref<K>) -> &Arc<K> {
        match &this.repr {
            Repr::Shared(value) => value,
            Repr::Word(word, made) => made.get_or_init(|| -> Arc<K> { Arc::new(from_bits(word.bits())) }),
        }
    }

    /// True if both hold the same value, as `Arc::ptr_eq` says, or for a word, the same bits; called as
    /// `Ref::ptr_eq(&a, &b)`.
    pub fn ptr_eq(this: &Ref<K>, other: &Ref<K>) -> bool {
        match (&this.repr, &other.repr) {
            (Repr::Shared(this), Repr::Shared(other)) => Arc::ptr_eq(this, other),
            (Repr::Word(this, _), Repr::Word(other, _)) => this.bits() == other.bits(),
            _ => false,
        }
    }
}

impl<K: 'static> Clone for Ref<K> {
    fn clone(&self) -> Ref<K> {
        match &self.repr {
            Repr::Shared(value) => Ref::new(Arc::clone(value)),
            Repr::Word(word, _) => Ref::word(*word),
        }
    }
}

impl<K: 'static> Deref for Ref<K> {
    type Target = K;

    #[inline]
    fn deref(&self) -> &K {
        match &self.repr {
            Repr::Shared(value) => value,
            Repr::Word(word, _) => word.get::<K>(),
        }
    }
}

impl<K: 'static> AsRef<K> for Ref<K> {
    fn as_ref(&self) -> &K {
        self
    }
}

impl<K: 'static> Borrow<K> for Ref<K> {
    fn borrow(&self) -> &K {
        self
    }
}

impl<K: 'static> From<Ref<K>> for Arc<K> {
    fn from(read: Ref<K>) -> Arc<K> {
        read.into_arc()
    }
}

impl<K: fmt::Debug + 'static> fmt::Debug for Ref<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&**self, f)
    }
}

impl<K: fmt::Display + 'static> fmt::Display for Ref<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&**self, f)
    }
}

impl<K: 'static> fmt::Pointer for Ref<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Pointer::fmt(Ref::as_arc(self), f)
    }
}

impl<K: PartialEq + 'static> PartialEq for Ref<K> {
    fn eq(&self, other: &Ref<K>) -> bool {
        **self == **other
    }
}

impl<K: Eq + 'static> Eq for Ref<K> {}

impl<K: PartialOrd + 'static> PartialOrd for Ref<K> {
    fn partial_cmp(&self, other: &Ref<K>) -> Option<Ordering> {
        (**self).partial_cmp(&**other)
    }
}

impl<K: Ord + 'static> Ord for Ref<K> {
    fn cmp(&self, other: &Ref<K>) -> Ordering {
        (**self).cmp(&**other)
    }
}

impl<K: Hash + 'static> Hash for Ref<K> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (**self).hash(state);
    }
}

#[cfg(test)]
mod tests {
    use super::Ref;
    use crate::word::Word;
    use std::sync::Arc;

    #[test]
    fn reads_as_its_value_and_hands_its_arc_on() {
        let value: Arc<String> = Arc::new("lithia".to_string());
        let read: Ref<String> = Ref::new(Arc::clone(&value));
        let copy: Ref<String> = read.clone();
        assert_eq!(read.len(), 6);
        assert_eq!(format!("{read} {copy:?}"), "lithia \"lithia\"");
        assert!(Ref::ptr_eq(&read, &copy) && Arc::ptr_eq(Ref::as_arc(&read), &value));
        assert_eq!(read, copy);
        let shared: Arc<String> = read.into();
        assert!(Arc::ptr_eq(&shared, &copy.into_arc()));
    }

    #[test]
    fn a_word_reads_as_its_value_and_makes_its_arc_on_demand() {
        let read: Ref<u64> = Ref::word(Word::of::<u64>(7));
        let copy: Ref<u64> = read.clone();
        assert_eq!((*read, format!("{copy:?}")), (7, "7".to_string()));
        assert!(Ref::ptr_eq(&read, &copy) && !Ref::ptr_eq(&copy, &Ref::word(Word::of::<u64>(8))));
        assert!(!Ref::ptr_eq(&copy, &Ref::new(Arc::new(7))));
        let arc: *const u64 = Arc::as_ptr(Ref::as_arc(&read));
        assert_eq!(format!("{read:p}"), format!("{arc:p}"));
        assert_eq!(Arc::as_ptr(&read.into_arc()), arc);
        assert_eq!(*copy.into_arc(), 7);
    }

    #[test]
    fn compares_hashes_and_points_as_its_value() {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        fn hash(value: &impl Hash) -> u64 {
            let mut hasher: DefaultHasher = DefaultHasher::new();
            value.hash(&mut hasher);
            hasher.finish()
        }
        let low: Ref<u32> = Ref::new(Arc::new(1));
        let high: Ref<u32> = Ref::new(Arc::new(2));
        let other_low: Ref<u32> = Ref::new(Arc::new(1));
        assert!(low != high && low == other_low && !Ref::ptr_eq(&low, &other_low));
        assert_eq!(low.partial_cmp(&high), Some(std::cmp::Ordering::Less));
        assert_eq!(high.cmp(&low), std::cmp::Ordering::Greater);
        assert_eq!(hash(&low), hash(&1u32));
        assert_ne!(hash(&low), hash(&high));
        assert_eq!(format!("{low:p}"), format!("{:p}", Arc::as_ptr(Ref::as_arc(&low))));
        assert_ne!(format!("{low:p}"), format!("{other_low:p}"));
    }
}
