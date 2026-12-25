// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Value cells: a word type's value (a primitive scalar of at most eight bytes, picked by `TypeId`) in one
//! atomic word that readers load without a lock, any other in an `Arc` (spec §6.1, §11.4 steps 1 and 5).

use std::any::{Any, TypeId};
use std::sync::Arc;

use crate::NodeValue;
use crate::api::handle::reference::Ref;
use crate::engine::sync::{ArcCell, WordCell};

/// A node's or an output's value: a word type's in a `WordCell`, any other in an `ArcCell`.
pub(crate) enum ValueCell<K> {
    Shared(ArcCell<K>),
    Word(WordCell),
}

impl<K: NodeValue> ValueCell<K> {
    pub(crate) fn new(value: Option<K>) -> ValueCell<K> {
        if is_word::<K>() {
            ValueCell::Word(WordCell::new(value.map(|value: K| -> u64 { to_bits(&value) })))
        } else {
            ValueCell::Shared(ArcCell::new(value.map(Arc::new)))
        }
    }

    /// The current value, as a read hands it out.
    #[inline]
    pub(crate) fn load(&self) -> Option<Ref<K>> {
        match self {
            ValueCell::Shared(cell) => cell.load_full().map(Ref::new),
            ValueCell::Word(cell) => cell.load().map(|bits: u64| -> Ref<K> { Ref::word(Word::of::<K>(bits)) }),
        }
    }

    /// Calls `f` with the current value, borrowed; a word is copied out first, so `f` runs unlocked.
    pub(crate) fn with<R>(&self, f: impl FnOnce(Option<&K>) -> R) -> R {
        match self {
            ValueCell::Shared(cell) => cell.with(f),
            ValueCell::Word(cell) => {
                let value: Option<K> = cell.load().map(from_bits::<K>);
                f(value.as_ref())
            }
        }
    }

    /// Empties the cell, giving its value, which no reader shares.
    pub(crate) fn take(&self) -> Option<K> {
        match self {
            ValueCell::Shared(cell) => cell.swap_then(None, || ()).0.and_then(Arc::into_inner),
            ValueCell::Word(cell) => {
                let value: Option<K> = cell.load().map(from_bits::<K>);
                cell.store_then(None, || ());
                value
            }
        }
    }

    /// Stores `next`; the `Arc` it replaced, which a word never has.
    pub(crate) fn replace(&self, next: Option<K>) -> Option<Arc<K>> {
        self.replace_then(next, || ()).0
    }

    /// Stores `next` and calls `then` before any reader can see it (spec §11.4 step 5); the `Arc` it
    /// replaced, which a word never has, and what `then` returned.
    pub(crate) fn replace_then<R>(&self, next: Option<K>, then: impl FnOnce() -> R) -> (Option<Arc<K>>, R) {
        match self {
            ValueCell::Shared(cell) => cell.swap_then(next.map(Arc::new), then),
            ValueCell::Word(cell) => (None, cell.store_then(next.map(|next: K| -> u64 { to_bits(&next) }), then)),
        }
    }

    /// `replace_then` for a value already in its `Arc`, which it keeps unless the value is a word.
    pub(crate) fn replace_shared_then<R>(&self, next: Arc<K>, then: impl FnOnce() -> R) -> (Option<Arc<K>>, R) {
        match self {
            ValueCell::Shared(cell) => cell.swap_then(Some(next), then),
            ValueCell::Word(cell) => (None, cell.store_then(Some(to_bits(&*next)), then)),
        }
    }
}

macro_rules! words {
    ($($variant:ident($ty:ty): |$v:ident| $to:expr, |$b:ident| $from:expr;)*) => {
        /// A word type's value, as a read hands it out in a `Ref`.
        #[derive(Clone, Copy)]
        pub(crate) enum Word {
            $($variant($ty)),*
        }

        /// Whether a `K` is held in a word.
        #[inline(always)]
        pub(crate) fn is_word<K: 'static>() -> bool {
            let id: TypeId = TypeId::of::<K>();
            false $(|| id == TypeId::of::<$ty>())*
        }

        /// The bits of `value`, a word type's.
        #[inline(always)]
        pub(crate) fn to_bits<K: 'static>(value: &K) -> u64 {
            let any: &dyn Any = value;
            $(if let Some($v) = any.downcast_ref::<$ty>() {
                let $v: $ty = *$v;
                return $to;
            })*
            unreachable!("lithia: a value held in a word is a word type's")
        }

        /// The value of a `K`, a word type, whose bits are `bits`.
        #[inline(always)]
        pub(crate) fn from_bits<K: 'static>(bits: u64) -> K {
            let mut out: Option<K> = None;
            $(if let Some(slot) = (&mut out as &mut dyn Any).downcast_mut::<Option<$ty>>() {
                let $b: u64 = bits;
                *slot = Some($from);
            })*
            match out {
                Some(value) => value,
                None => unreachable!("lithia: a value held in a word is a word type's"),
            }
        }

        impl Word {
            /// The word of a `K`, a word type, whose bits are `bits`.
            #[inline(always)]
            pub(crate) fn of<K: 'static>(bits: u64) -> Word {
                let id: TypeId = TypeId::of::<K>();
                $(if id == TypeId::of::<$ty>() {
                    let $b: u64 = bits;
                    return Word::$variant($from);
                })*
                unreachable!("lithia: a value held in a word is a word type's")
            }

            /// The value, borrowed as the `K` it was made from.
            #[inline(always)]
            pub(crate) fn get<K: 'static>(&self) -> &K {
                let value: Option<&K> = match self {
                    $(Word::$variant($v) => ($v as &dyn Any).downcast_ref::<K>()),*
                };
                match value {
                    Some(value) => value,
                    None => unreachable!("lithia: a word is read as the type it was made from"),
                }
            }

            /// The value's bits.
            #[inline(always)]
            pub(crate) fn bits(self) -> u64 {
                match self {
                    $(Word::$variant($v) => $to),*
                }
            }
        }
    };
}

words! {
    U8(u8): |v| u64::from(v), |b| b as u8;
    U16(u16): |v| u64::from(v), |b| b as u16;
    U32(u32): |v| u64::from(v), |b| b as u32;
    U64(u64): |v| v, |b| b;
    Usize(usize): |v| v as u64, |b| b as usize;
    I8(i8): |v| v as u8 as u64, |b| b as u8 as i8;
    I16(i16): |v| v as u16 as u64, |b| b as u16 as i16;
    I32(i32): |v| v as u32 as u64, |b| b as u32 as i32;
    I64(i64): |v| v as u64, |b| b as i64;
    Isize(isize): |v| v as usize as u64, |b| b as usize as isize;
    F32(f32): |v| u64::from(v.to_bits()), |b| f32::from_bits(b as u32);
    F64(f64): |v| v.to_bits(), |b| f64::from_bits(b);
    Bool(bool): |v| u64::from(v), |b| b != 0;
    Char(char): |v| u64::from(v), |b| char::from_u32(b as u32).unwrap_or_default();
}

#[cfg(test)]
mod tests {
    use super::{Word, from_bits, is_word, to_bits};

    fn round_trip<K: Copy + PartialEq + std::fmt::Debug + 'static>(value: K) {
        assert!(is_word::<K>());
        let bits: u64 = to_bits(&value);
        assert_eq!(from_bits::<K>(bits), value);
        let word: Word = Word::of::<K>(bits);
        assert_eq!(*word.get::<K>(), value);
        assert_eq!(word.bits(), bits);
    }

    #[test]
    fn every_word_type_keeps_its_value_through_its_bits() {
        round_trip(u8::MAX);
        round_trip(u16::MAX);
        round_trip(u32::MAX);
        round_trip(u64::MAX);
        round_trip(usize::MAX);
        round_trip(i8::MIN);
        round_trip(i16::MIN);
        round_trip(i32::MIN);
        round_trip(i64::MIN);
        round_trip(isize::MIN);
        round_trip(-1.5f32);
        round_trip(f64::MIN_POSITIVE);
        round_trip(true);
        round_trip('λ');
        assert_eq!(to_bits(&-0.0f64), (-0.0f64).to_bits());
        assert!(from_bits::<f64>(to_bits(&f64::NAN)).is_nan());
    }

    #[test]
    fn other_types_are_not_words() {
        assert!(!is_word::<()>());
        assert!(!is_word::<u128>());
        assert!(!is_word::<Option<u32>>());
        assert!(!is_word::<[u64; 1]>());
        assert!(!is_word::<String>());
    }
}
