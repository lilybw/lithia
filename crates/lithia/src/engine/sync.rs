// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The engine's locks, atomics and thread-locals: std's and parking_lot's, or loom's under `--cfg lithia_loom`, so the
//! model checker sees each (spec §11.4 step 8); `clippy.toml` keeps others out but where a use says why loom need not.

#![allow(clippy::disallowed_types)]

#[cfg(not(lithia_loom))]
use std::sync::atomic::Ordering;

#[cfg(not(lithia_loom))]
pub(crate) use parking_lot::MutexGuard;

/// A non-poisoning mutex: parking_lot's, or loom's under `--cfg lithia_loom`.
#[cfg(not(lithia_loom))]
#[derive(Default)]
pub(crate) struct Mutex<T: ?Sized>(parking_lot::Mutex<T>);

#[cfg(not(lithia_loom))]
impl<T> Mutex<T> {
    pub(crate) const fn new(value: T) -> Mutex<T> {
        Mutex(parking_lot::Mutex::new(value))
    }
}

/// The lock of a value whose type ends unsized, such as a node's scheduling state (spec §11.4 step 1).
#[cfg(not(lithia_loom))]
impl<T: ?Sized> Mutex<T> {
    #[inline]
    pub(crate) fn lock(&self) -> MutexGuard<'_, T> {
        self.0.lock()
    }

    #[inline]
    pub(crate) fn get_mut(&mut self) -> &mut T {
        self.0.get_mut()
    }

    /// Whether a thread holds the lock, for a test that checks none does where one must not.
    #[cfg(test)]
    pub(crate) fn is_locked(&self) -> bool {
        self.0.is_locked()
    }
}

/// Declares an atomic of the engine over std's, with the operations the engine uses.
#[cfg(not(lithia_loom))]
macro_rules! atomic {
    ($(#[$doc:meta])* $name:ident, $std:ty, $value:ty $(, $int:ident)?) => {
        $(#[$doc])*
        #[derive(Debug, Default)]
        #[repr(transparent)]
        pub(crate) struct $name($std);

        // One set of operations for every width; not every atomic uses each.
        #[allow(dead_code)]
        impl $name {
            pub(crate) const fn new(value: $value) -> $name {
                $name(<$std>::new(value))
            }

            #[inline]
            pub(crate) fn load(&self, order: Ordering) -> $value {
                self.0.load(order)
            }

            #[inline]
            pub(crate) fn store(&self, value: $value, order: Ordering) {
                self.0.store(value, order)
            }

            #[inline]
            pub(crate) fn swap(&self, value: $value, order: Ordering) -> $value {
                self.0.swap(value, order)
            }

            #[inline]
            pub(crate) fn compare_exchange_weak(
                &self,
                current: $value,
                new: $value,
                success: Ordering,
                failure: Ordering,
            ) -> Result<$value, $value> {
                self.0.compare_exchange_weak(current, new, success, failure)
            }

            #[inline]
            pub(crate) fn compare_exchange(
                &self,
                current: $value,
                new: $value,
                success: Ordering,
                failure: Ordering,
            ) -> Result<$value, $value> {
                self.0.compare_exchange(current, new, success, failure)
            }

            #[inline]
            pub(crate) fn fetch_update(
                &self,
                set: Ordering,
                fetch: Ordering,
                f: impl FnMut($value) -> Option<$value>,
            ) -> Result<$value, $value> {
                self.0.fetch_update(set, fetch, f)
            }
        }

        $(atomic!(@$int $name, $value);)?
    };
    (@int $name:ident, $value:ty) => {
        #[allow(dead_code)]
        impl $name {
            #[inline]
            pub(crate) fn fetch_add(&self, value: $value, order: Ordering) -> $value {
                self.0.fetch_add(value, order)
            }

            #[inline]
            pub(crate) fn fetch_sub(&self, value: $value, order: Ordering) -> $value {
                self.0.fetch_sub(value, order)
            }

            #[inline]
            pub(crate) fn fetch_and(&self, value: $value, order: Ordering) -> $value {
                self.0.fetch_and(value, order)
            }

            #[inline]
            pub(crate) fn fetch_or(&self, value: $value, order: Ordering) -> $value {
                self.0.fetch_or(value, order)
            }

            #[inline]
            pub(crate) fn fetch_max(&self, value: $value, order: Ordering) -> $value {
                self.0.fetch_max(value, order)
            }
        }
    };
}

#[cfg(not(lithia_loom))]
atomic!(
    /// An atomic flag of the engine.
    AtomicBool, std::sync::atomic::AtomicBool, bool
);
#[cfg(not(lithia_loom))]
atomic!(
    /// An atomic `u32` of the engine.
    AtomicU32, std::sync::atomic::AtomicU32, u32, int
);
#[cfg(not(lithia_loom))]
atomic!(
    /// An atomic `u64` of the engine.
    AtomicU64, std::sync::atomic::AtomicU64, u64, int
);
#[cfg(not(lithia_loom))]
atomic!(
    /// An atomic `usize` of the engine.
    AtomicUsize, std::sync::atomic::AtomicUsize, usize, int
);

#[cfg(lithia_loom)]
pub(crate) use loom::sync::MutexGuard;
#[cfg(lithia_loom)]
pub(crate) use loom::sync::atomic::fence;
#[cfg(lithia_loom)]
pub(crate) use loom::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize};
/// A memory fence; loom checks `SeqCst` fences, though it treats `SeqCst` accesses as `AcqRel`.
#[cfg(not(lithia_loom))]
pub(crate) use std::sync::atomic::fence;

/// Orders a `SeqCst` write of this thread before its `SeqCst` read of another location, as their single total order
/// does; a fence under loom alone, which treats `SeqCst` accesses as `AcqRel` and checks only fences.
#[inline(always)]
pub(crate) fn seq_cst_handshake() {
    #[cfg(lithia_loom)]
    fence(std::sync::atomic::Ordering::SeqCst);
}

/// A static on cache lines of its own, so writes to its neighbours do not stall its readers on
/// other cores; 128 bytes, as adjacent-line prefetchers fetch lines in pairs.
#[repr(align(128))]
pub(crate) struct Padded<T>(pub(crate) T);

impl<T> std::ops::Deref for Padded<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

/// Non-poisoning mutex over loom's, with parking_lot's interface.
#[cfg(lithia_loom)]
pub(crate) struct Mutex<T: ?Sized>(loom::sync::Mutex<T>);

#[cfg(lithia_loom)]
impl<T> Mutex<T> {
    pub(crate) fn new(value: T) -> Mutex<T> {
        Mutex(loom::sync::Mutex::new(value))
    }
}

#[cfg(lithia_loom)]
impl<T: ?Sized> Mutex<T> {
    pub(crate) fn lock(&self) -> MutexGuard<'_, T> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn get_mut(&mut self) -> &mut T {
        self.0.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Replaceable `Option<Arc<T>>`: a recursive reader-writer lock, so a read inside `with` cannot wait behind a queued
/// write, and a write costs the same however many threads read, unlike a lock-free cell's; loom's mutex under loom.
#[cfg(not(lithia_loom))]
pub(crate) struct ArcCell<T>(parking_lot::RecursiveRwLock<Slot<T>>);

/// What an `ArcCell` holds: a shared value, or none.
type Slot<T> = Option<std::sync::Arc<T>>;

#[cfg(lithia_loom)]
pub(crate) struct ArcCell<T>(Mutex<Slot<T>>);

impl<T> ArcCell<T> {
    pub(crate) fn new(value: Slot<T>) -> ArcCell<T> {
        #[cfg(not(lithia_loom))]
        return ArcCell(parking_lot::RecursiveRwLock::new(value));
        #[cfg(lithia_loom)]
        return ArcCell(Mutex::new(value));
    }

    /// The current value, as a new reference.
    pub(crate) fn load_full(&self) -> Slot<T> {
        #[cfg(not(lithia_loom))]
        return self.0.read().clone();
        #[cfg(lithia_loom)]
        return self.0.lock().clone();
    }

    /// Calls `f` with the current value, borrowed, so no reference count changes.
    pub(crate) fn with<R>(&self, f: impl FnOnce(Option<&T>) -> R) -> R {
        #[cfg(not(lithia_loom))]
        return f(self.0.read().as_deref());
        #[cfg(lithia_loom)]
        return f(self.0.lock().as_deref());
    }

    /// Puts `value` in place of the current value and returns that, if this cell holds the only
    /// reference to it, with what `then` returns, called before the lock is released; else `value`.
    #[inline]
    pub(crate) fn replace_unique_then<R>(&self, value: T, then: impl FnOnce() -> R) -> Result<(T, R), T> {
        #[cfg(not(lithia_loom))]
        let mut slot: parking_lot::RecursiveRwLockWriteGuard<'_, Slot<T>> = self.0.write();
        #[cfg(lithia_loom)]
        let mut slot: MutexGuard<'_, Slot<T>> = self.0.lock();
        let old: T = replace_in(&mut slot, value)?;
        Ok((old, then()))
    }

    /// Overwrites the current value with `value`, if this cell holds the only reference to it, and
    /// returns what `then` returns, called before the lock is released; else `value`. For a `T` without drop glue.
    #[inline]
    pub(crate) fn overwrite_unique_then<R>(&self, value: T, then: impl FnOnce() -> R) -> Result<R, T> {
        debug_assert!(!std::mem::needs_drop::<T>(), "lithia: the old value would drop under the cell's lock");
        #[cfg(not(lithia_loom))]
        let mut slot: parking_lot::RecursiveRwLockWriteGuard<'_, Slot<T>> = self.0.write();
        #[cfg(lithia_loom)]
        let mut slot: MutexGuard<'_, Slot<T>> = self.0.lock();
        match slot.as_mut().and_then(std::sync::Arc::get_mut) {
            Some(current) => {
                *current = value;
                Ok(then())
            }
            None => Err(value),
        }
    }

    /// Replaces the value, returning the previous one with what `then` returns, called before the lock is released.
    #[inline]
    pub(crate) fn swap_then<R>(&self, value: Slot<T>, then: impl FnOnce() -> R) -> (Slot<T>, R) {
        #[cfg(not(lithia_loom))]
        let mut slot: parking_lot::RecursiveRwLockWriteGuard<'_, Slot<T>> = self.0.write();
        #[cfg(lithia_loom)]
        let mut slot: MutexGuard<'_, Slot<T>> = self.0.lock();
        let previous: Slot<T> = std::mem::replace(&mut *slot, value);
        (previous, then())
    }

    /// Calls `f` with the slot under the cell's lock, so a change of it and what goes with it land together.
    pub(crate) fn update<R>(&self, f: impl FnOnce(&mut Slot<T>) -> R) -> R {
        #[cfg(not(lithia_loom))]
        return f(&mut self.0.write());
        #[cfg(lithia_loom)]
        return f(&mut self.0.lock());
    }
}

/// A sequence lock over one word: a reader loads the count, the word and the count again, writing
/// nothing; a writer makes the count odd while it stores the word and stamps it (spec §11.4 steps 1, 5).
pub(crate) struct WordCell {
    count: AtomicU64,
    word: AtomicU64,
}

/// Set in the count while a write is under way.
const WRITING: u64 = 1;
/// Set in the count while the cell holds no value.
const EMPTY: u64 = 2;
/// What each write adds to the count.
const STEP: u64 = 4;

impl WordCell {
    pub(crate) fn new(word: Option<u64>) -> WordCell {
        let count: u64 = if word.is_some() { 0 } else { EMPTY };
        WordCell { count: AtomicU64::new(count), word: AtomicU64::new(word.unwrap_or(0)) }
    }

    /// The word, or none while the cell is empty; waits out a write under way.
    #[inline]
    pub(crate) fn load(&self) -> Option<u64> {
        let mut spins: u32 = 0;
        loop {
            let before: u64 = self.count.load(std::sync::atomic::Ordering::Acquire);
            if before & WRITING == 0 {
                let word: u64 = self.word.load(std::sync::atomic::Ordering::Relaxed);
                // Orders the word's load before the count's: a word stored after `before` moves the count.
                fence(std::sync::atomic::Ordering::Acquire);
                if self.count.load(std::sync::atomic::Ordering::Relaxed) == before {
                    return (before & EMPTY == 0).then_some(word);
                }
            }
            wait(&mut spins);
        }
    }

    /// Stores `word`, or empties the cell, and calls `then` before any reader can see it; returns what
    /// `then` returned.
    #[inline]
    pub(crate) fn store_then<R>(&self, word: Option<u64>, then: impl FnOnce() -> R) -> R {
        let before: u64 = self.begin();
        if let Some(word) = word {
            self.word.store(word, std::sync::atomic::Ordering::Relaxed);
        }
        let taken: R = then();
        let empty: u64 = if word.is_none() { EMPTY } else { 0 };
        self.count.store((before.wrapping_add(STEP) & !EMPTY) | empty, std::sync::atomic::Ordering::Release);
        taken
    }

    /// Makes the count odd, once no other write is under way; the count it found.
    #[inline]
    fn begin(&self) -> u64 {
        let mut spins: u32 = 0;
        loop {
            let before: u64 = self.count.load(std::sync::atomic::Ordering::Relaxed);
            if before & WRITING == 0
                && self
                    .count
                    .compare_exchange_weak(
                        before,
                        before | WRITING,
                        // SeqCst against a new stream's flag: see `Header::notify_changes`.
                        std::sync::atomic::Ordering::SeqCst,
                        std::sync::atomic::Ordering::Relaxed,
                    )
                    .is_ok()
            {
                // Orders the odd count before the word's store, for a reader that loads that word.
                fence(std::sync::atomic::Ordering::Release);
                return before;
            }
            wait(&mut spins);
        }
    }
}

/// Lets a write under way finish: spins, then yields once `spins` says spinning has gone on; loom's `yield_now` in models.
#[inline]
fn wait(spins: &mut u32) {
    #[cfg(not(lithia_loom))]
    if *spins < 64 {
        *spins += 1;
        std::hint::spin_loop();
    } else {
        std::thread::yield_now();
    }
    #[cfg(lithia_loom)]
    {
        let _ = spins;
        loom::thread::yield_now();
    }
}

/// `ArcCell::replace_unique_then` on the locked slot: `get_mut` proves no other `Arc` or `Weak` is left.
fn replace_in<T>(slot: &mut Slot<T>, value: T) -> Result<T, T> {
    match slot.as_mut().and_then(std::sync::Arc::get_mut) {
        Some(current) => Ok(std::mem::replace(current, value)),
        None => Err(value),
    }
}

/// Declares thread-locals with `const` initializers through std, or through loom, whose model
/// threads share one OS thread and whose macro takes the initializer as a plain expression.
macro_rules! thread_local_shim {
    ($($(#[$attr:meta])* $vis:vis static $name:ident: $t:ty = const $init:block;)*) => {
        #[cfg(not(lithia_loom))]
        std::thread_local!($($(#[$attr])* $vis static $name: $t = const $init;)*);
        #[cfg(lithia_loom)]
        loom::thread_local!($($(#[$attr])* $vis static $name: $t = $init;)*);
    };
}

pub(crate) use thread_local_shim as thread_local;

/// Lets other threads run while this one waits for one of them: std's, or loom's under `--cfg lithia_loom`.
pub(crate) fn yield_now() {
    #[cfg(not(lithia_loom))]
    std::thread::yield_now();
    #[cfg(lithia_loom)]
    loom::thread::yield_now();
}

#[cfg(all(test, not(lithia_loom)))]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn a_word_cell_holds_what_was_stored_and_whether_it_has_a_value() {
        assert_eq!(WordCell::new(Some(9)).load(), Some(9));
        let cell: WordCell = WordCell::new(None);
        assert_eq!(cell.load(), None);
        cell.store_then(Some(5), || ());
        assert_eq!(cell.load(), Some(5));
        cell.store_then(None, || ());
        assert_eq!(cell.load(), None);
        cell.store_then(Some(6), || ());
        assert_eq!(cell.load(), Some(6));
    }

    #[test]
    fn a_write_marks_the_count_while_it_runs_and_moves_it_on_by_a_step() {
        let cell: WordCell = WordCell::new(Some(1));
        let mut during: u64 = 0;
        cell.store_then(Some(2), || during = cell.count.load(Ordering::Relaxed));
        assert_eq!(during & WRITING, WRITING, "readers wait while the word is stored");
        assert_eq!(cell.count.load(Ordering::Relaxed), STEP);
        cell.store_then(Some(3), || ());
        assert_eq!(cell.count.load(Ordering::Relaxed), 2 * STEP);
        cell.store_then(None, || ());
        assert_eq!(cell.count.load(Ordering::Relaxed), (3 * STEP) | EMPTY);
        cell.store_then(Some(4), || ());
        assert_eq!(cell.count.load(Ordering::Relaxed), 4 * STEP, "a store clears the empty mark");
    }
}
