// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `Ref`: a node's value as a read returned it (spec §3.3).

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::{Add, BitAnd, BitOr, BitXor, Deref, Div, Mul, Neg, Not, Rem, Shl, Shr, Sub};
use std::sync::Arc;

use crate::engine::value_cell::{Word, is_word, to_bits};

/// A node's value as one read saw it: it derefs to the value, and later writes leave it as it is.
/// `let seen: Ref<u32> = count.get(); let doubled: u32 = *seen * 2;`
pub struct Ref<K> {
    repr: Repr<K>,
}

/// An `Arc` of the value, or a word type's value itself (spec §3.3, §6.1).
enum Repr<K> {
    Shared(Arc<K>),
    Word(Word),
}

impl<K: 'static> Ref<K> {
    pub(crate) fn new(value: Arc<K>) -> Ref<K> {
        Ref { repr: Repr::Shared(value) }
    }

    #[inline]
    pub(crate) fn word(word: Word) -> Ref<K> {
        Ref { repr: Repr::Word(word) }
    }

    /// Whether a reader besides the cell and `this` holds the value's `Arc`; a word is never shared.
    pub(crate) fn is_held_by_another_reader(this: &Ref<K>) -> bool {
        match &this.repr {
            Repr::Shared(value) => Arc::strong_count(value) > 2,
            Repr::Word(_) => false,
        }
    }

    /// True if both hold the same value, as `Arc::ptr_eq` says, or for a word, the same bits; called as
    /// `Ref::ptr_eq(&a, &b)`.
    pub fn ptr_eq(this: &Ref<K>, other: &Ref<K>) -> bool {
        match (&this.repr, &other.repr) {
            (Repr::Shared(this), Repr::Shared(other)) => Arc::ptr_eq(this, other),
            (Repr::Word(this), Repr::Word(other)) => this.bits() == other.bits(),
            _ => false,
        }
    }
}

impl<K: 'static> Clone for Ref<K> {
    fn clone(&self) -> Ref<K> {
        match &self.repr {
            Repr::Shared(value) => Ref::new(Arc::clone(value)),
            Repr::Word(word) => Ref::word(*word),
        }
    }
}

impl<K: 'static> Deref for Ref<K> {
    type Target = K;

    #[inline]
    fn deref(&self) -> &K {
        match &self.repr {
            Repr::Shared(value) => value,
            Repr::Word(word) => word.get::<K>(),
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
        // Where the value is: in its `Arc`, as `Arc`'s own `Pointer` says, or in this `Ref` for a word.
        fmt::Pointer::fmt(&std::ptr::from_ref::<K>(self), f)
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

/// Compares the value with a `K`, as in `first == *count.get()` ([spec §3.1](https://lilybw.com/lithia/spec/#31-node),
/// [§3.3](https://lilybw.com/lithia/spec/#33-nodes-and-views)).
impl<K: PartialEq + 'static> PartialEq<K> for Ref<K> {
    fn eq(&self, other: &K) -> bool {
        **self == *other
    }
}

/// Orders the value against a `K`, as in `first < *count.get()`.
impl<K: PartialOrd + 'static> PartialOrd<K> for Ref<K> {
    fn partial_cmp(&self, other: &K) -> Option<Ordering> {
        (**self).partial_cmp(other)
    }
}

impl PartialEq<str> for Ref<String> {
    fn eq(&self, other: &str) -> bool {
        **self == *other
    }
}

impl<'a> PartialEq<&'a str> for Ref<String> {
    fn eq(&self, other: &&'a str) -> bool {
        **self == **other
    }
}

impl PartialEq<Ref<String>> for str {
    fn eq(&self, other: &Ref<String>) -> bool {
        *self == **other
    }
}

impl PartialEq<Ref<String>> for &str {
    fn eq(&self, other: &Ref<String>) -> bool {
        **self == **other
    }
}

// A value compared with a `Ref`, as in `*count.get() == first`, for the types the orphan rule allows:
// a generic `K` on the left cannot be given an impl for `Ref<K>` (spec §3.3).
macro_rules! compared_with_ref {
    ($(<$($param:ident),*> $ty:ty;)*) => {$(
        impl<$($param: PartialEq + 'static),*> PartialEq<Ref<$ty>> for $ty {
            fn eq(&self, other: &Ref<$ty>) -> bool {
                *self == **other
            }
        }

        impl<$($param: PartialOrd + 'static),*> PartialOrd<Ref<$ty>> for $ty {
            fn partial_cmp(&self, other: &Ref<$ty>) -> Option<Ordering> {
                self.partial_cmp(&**other)
            }
        }
    )*};
}

compared_with_ref! {
    <> u8; <> u16; <> u32; <> u64; <> u128; <> usize;
    <> i8; <> i16; <> i32; <> i64; <> i128; <> isize;
    <> f32; <> f64; <> bool; <> char; <> String;
    <T> Option<T>; <T> Vec<T>;
}

/// A `Ref` of `value`, held as a read of a node of it would hold it ([spec §3.3]).
/// `let fallback: Ref<String> = Ref::from("none".to_string());`
///
/// [spec §3.3]: https://lilybw.com/lithia/spec/#33-nodes-and-views
impl<K: 'static> From<K> for Ref<K> {
    fn from(value: K) -> Ref<K> {
        if is_word::<K>() { Ref::word(Word::of::<K>(to_bits(&value))) } else { Ref::new(Arc::new(value)) }
    }
}

/// A `Ref` sharing `value`'s `Arc`, or holding the value itself for a word type
/// ([spec §3.3](https://lilybw.com/lithia/spec/#33-nodes-and-views)).
impl<K: 'static> From<Arc<K>> for Ref<K> {
    fn from(value: Arc<K>) -> Ref<K> {
        if is_word::<K>() { Ref::word(Word::of::<K>(to_bits(&*value))) } else { Ref::new(value) }
    }
}

/// Iterates the value in place, as `for row in &rows.get()` does
/// ([spec §3.3](https://lilybw.com/lithia/spec/#33-nodes-and-views)).
impl<'a, K: 'static> IntoIterator for &'a Ref<K>
where
    &'a K: IntoIterator,
{
    type Item = <&'a K as IntoIterator>::Item;
    type IntoIter = <&'a K as IntoIterator>::IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        (**self).into_iter()
    }
}

// An operator on a `Ref` is the operator on a reference to its value, so it clones nothing and applies where
// `&K` has it, as for the primitives; the other side is a `K`, a `&K`, a `Ref<K>` or a `&Ref<K>` (spec §3.3).
macro_rules! operators {
    ($($op:ident $method:ident;)*) => {$(
        impl<K: 'static, O> $op<K> for Ref<K>
        where
            for<'a> &'a K: $op<K, Output = O>,
        {
            type Output = O;

            fn $method(self, other: K) -> O {
                (&*self).$method(other)
            }
        }

        impl<'b, K: 'static, O> $op<&'b K> for Ref<K>
        where
            for<'a> &'a K: $op<&'b K, Output = O>,
        {
            type Output = O;

            fn $method(self, other: &'b K) -> O {
                (&*self).$method(other)
            }
        }

        impl<K: 'static, O> $op<Ref<K>> for Ref<K>
        where
            for<'a, 'b> &'a K: $op<&'b K, Output = O>,
        {
            type Output = O;

            fn $method(self, other: Ref<K>) -> O {
                (&*self).$method(&*other)
            }
        }

        impl<'b, K: 'static, O> $op<&'b Ref<K>> for Ref<K>
        where
            for<'a> &'a K: $op<&'b K, Output = O>,
        {
            type Output = O;

            fn $method(self, other: &'b Ref<K>) -> O {
                (&*self).$method(&**other)
            }
        }

        impl<'s, K: 'static, O> $op<K> for &'s Ref<K>
        where
            &'s K: $op<K, Output = O>,
        {
            type Output = O;

            fn $method(self, other: K) -> O {
                (&**self).$method(other)
            }
        }

        impl<'s, 'b, K: 'static, O> $op<&'b K> for &'s Ref<K>
        where
            &'s K: $op<&'b K, Output = O>,
        {
            type Output = O;

            fn $method(self, other: &'b K) -> O {
                (&**self).$method(other)
            }
        }

        impl<'s, K: 'static, O> $op<Ref<K>> for &'s Ref<K>
        where
            for<'b> &'s K: $op<&'b K, Output = O>,
        {
            type Output = O;

            fn $method(self, other: Ref<K>) -> O {
                (&**self).$method(&*other)
            }
        }

        impl<'s, 'b, K: 'static, O> $op<&'b Ref<K>> for &'s Ref<K>
        where
            &'s K: $op<&'b K, Output = O>,
        {
            type Output = O;

            fn $method(self, other: &'b Ref<K>) -> O {
                (&**self).$method(&**other)
            }
        }
    )*};
}

operators! {
    Add add; Sub sub; Mul mul; Div div; Rem rem;
    BitAnd bitand; BitOr bitor; BitXor bitxor; Shl shl; Shr shr;
}

// `-` and `!` on a `Ref`, as on a reference to its value.
macro_rules! unary_operators {
    ($($op:ident $method:ident;)*) => {$(
        impl<K: 'static, O> $op for Ref<K>
        where
            for<'a> &'a K: $op<Output = O>,
        {
            type Output = O;

            fn $method(self) -> O {
                (&*self).$method()
            }
        }

        impl<'s, K: 'static, O> $op for &'s Ref<K>
        where
            &'s K: $op<Output = O>,
        {
            type Output = O;

            fn $method(self) -> O {
                (&**self).$method()
            }
        }
    )*};
}

unary_operators! {
    Neg neg; Not not;
}

#[cfg(test)]
mod tests {
    use super::Ref;
    use crate::engine::value_cell::Word;
    use std::sync::Arc;

    #[test]
    fn reads_as_its_value_and_shares_its_arc() {
        let value: Arc<String> = Arc::new("lithia".to_string());
        let read: Ref<String> = Ref::new(Arc::clone(&value));
        let copy: Ref<String> = read.clone();
        assert_eq!(read.len(), 6);
        assert_eq!(format!("{read} {copy:?}"), "lithia \"lithia\"");
        assert!(Ref::ptr_eq(&read, &copy) && Arc::strong_count(&value) == 3);
        assert_eq!(format!("{read:p}"), format!("{:p}", Arc::as_ptr(&value)));
        assert_eq!(read, copy);
    }

    #[test]
    fn a_word_reads_as_its_value_and_compares_its_bits() {
        let read: Ref<u64> = Ref::word(Word::of::<u64>(7));
        let copy: Ref<u64> = read.clone();
        assert_eq!((*read, format!("{copy:?}")), (7, "7".to_string()));
        assert!(Ref::ptr_eq(&read, &copy) && !Ref::ptr_eq(&copy, &Ref::word(Word::of::<u64>(8))));
        assert!(!Ref::ptr_eq(&copy, &Ref::new(Arc::new(7))));
        assert_eq!(format!("{read:p}"), format!("{:p}", std::ptr::from_ref::<u64>(&read)));
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn a_ref_is_two_words() {
        // The word's tag leaves room for the other variant's niche: a read moves 16 bytes.
        assert_eq!(std::mem::size_of::<Ref<u64>>(), 2 * std::mem::size_of::<u64>());
        assert_eq!(std::mem::size_of::<Ref<String>>(), 2 * std::mem::size_of::<u64>());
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
        assert_eq!(format!("{low:p}"), format!("{:p}", std::ptr::from_ref::<u32>(&low)));
        assert_ne!(format!("{low:p}"), format!("{other_low:p}"));
    }

    #[test]
    fn compares_with_its_value_type_either_way() {
        let word: Ref<u32> = Ref::word(Word::of::<u32>(3));
        let name: Ref<String> = Ref::new(Arc::new("lithia".to_string()));
        let rows: Ref<Vec<u8>> = Ref::new(Arc::new(vec![1, 2]));
        let none: Ref<Option<i64>> = Ref::new(Arc::new(None));
        assert!(word == 3 && 3 == word && word != 4 && 4 != word);
        assert!(word < 4 && 2 < word && word >= 3 && 3 <= word);
        assert!(name == "lithia" && "lithia" == name && name == *"lithia" && *"lithia" == name);
        let owned: String = "lithia".to_string();
        assert!(name == owned && owned == name && name != "lithion");
        // Each way round, a string that differs is unequal.
        assert!(name != *"lithion" && "lithion" != name && *"lithion" != name);
        assert!(rows == vec![1, 2] && vec![1, 2] == rows && rows < vec![1, 3] && vec![1] < rows);
        assert!(none == None && None == none && none < Some(0) && Some(0) > none);
        let not_a_number: f64 = f64::NAN;
        let nan: Ref<f64> = Ref::new(Arc::new(not_a_number));
        assert!(nan != not_a_number && not_a_number != nan && nan.partial_cmp(&0.0).is_none());
    }

    #[test]
    fn a_value_is_shared_once_a_reader_beside_the_cell_and_the_ref_holds_it() {
        let value: Arc<u32> = Arc::new(7);
        // The cell's reference and this one.
        let read: Ref<u32> = Ref::new(Arc::clone(&value));
        drop(value);
        let cell: Arc<u32> = match &read.repr {
            super::Repr::Shared(arc) => Arc::clone(arc),
            super::Repr::Word(_) => unreachable!(),
        };
        assert!(!Ref::is_held_by_another_reader(&read), "the cell and the ref");
        let reader: Ref<u32> = read.clone();
        assert!(Ref::is_held_by_another_reader(&read), "a reader besides");
        drop((reader, cell));
        assert!(!Ref::is_held_by_another_reader(&read));
        assert!(!Ref::is_held_by_another_reader(&Ref::<u64>::word(Word::of::<u64>(1))), "a word is never shared");
    }

    #[test]
    fn built_from_a_value_or_an_arc_it_is_held_as_a_read_holds_it() {
        let word: Ref<u64> = Ref::from(7u64);
        assert!(Ref::ptr_eq(&word, &Ref::word(Word::of::<u64>(7))));
        assert!(Ref::ptr_eq(&Ref::from(Arc::new(7u64)), &word));
        let shared: Arc<String> = Arc::new("lithia".to_string());
        let read: Ref<String> = Ref::from(Arc::clone(&shared));
        assert_eq!(format!("{read:p}"), format!("{:p}", Arc::as_ptr(&shared)));
        assert_eq!(Arc::strong_count(&shared), 2);
        let built: Ref<String> = "lithia".to_string().into();
        assert!(built == read && !Ref::ptr_eq(&built, &read));
    }

    #[test]
    fn operates_and_iterates_as_a_reference_to_its_value() {
        use std::num::Wrapping;
        let (six, four): (Ref<u32>, Ref<u32>) = (Ref::from(6u32), Ref::from(4u32));
        assert_eq!((six.clone() + 1, six.clone() - &four, &six * four.clone(), &six / &four), (7, 2, 24, 1));
        assert_eq!((six.clone() % 4, &six & 3, &six | &four, six.clone() ^ &four), (2, 2, 6, 2));
        assert_eq!((six.clone() << 1u32, &six >> 1u32, !&six, -Ref::from(-2i64)), (12, 3, !6u32, 2));
        // A value held in its `Arc`: the operator applies to the reference, cloning nothing.
        let wrapped: Ref<Wrapping<u8>> = Ref::from(Wrapping(250u8));
        assert_eq!(&wrapped + Wrapping(10), Wrapping(4));
        assert_eq!(wrapped.clone() * &wrapped, Wrapping(36));
        let rows: Ref<Vec<u32>> = Ref::from(vec![1, 2, 3]);
        let mut seen: Vec<u32> = Vec::new();
        for row in &rows {
            seen.push(*row);
        }
        assert_eq!(seen, *rows);
    }
}
