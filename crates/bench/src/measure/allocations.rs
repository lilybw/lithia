// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Counting allocations: the global allocator the harness's binaries and the allocation benchmark
//! install, which counts allocations and their bytes on every thread while a count is on.

use std::alloc::{GlobalAlloc, Layout};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static COUNTING: AtomicBool = AtomicBool::new(false);
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static ALLOCATED: AtomicU64 = AtomicU64::new(0);

/// An allocator that counts allocations and their bytes, on every thread, while a count is on:
/// `Counting(std::alloc::System)`.
pub struct Counting<A>(pub A);

/// This build's allocator, counting: mimalloc with the `mimalloc` feature, else the system's.
#[cfg(feature = "mimalloc")]
pub type Allocator = Counting<mimalloc::MiMalloc>;
/// This build's allocator, counting: mimalloc with the `mimalloc` feature, else the system's.
#[cfg(not(feature = "mimalloc"))]
pub type Allocator = Counting<std::alloc::System>;

/// The value to install: `#[global_allocator] static A: Allocator = ALLOCATOR;`.
#[cfg(feature = "mimalloc")]
pub const ALLOCATOR: Allocator = Counting(mimalloc::MiMalloc);
/// The value to install: `#[global_allocator] static A: Allocator = ALLOCATOR;`.
#[cfg(not(feature = "mimalloc"))]
pub const ALLOCATOR: Allocator = Counting(std::alloc::System);

/// The name of the allocator [`Allocator`] wraps, as the results record it.
pub const NAME: &str = if cfg!(feature = "mimalloc") { "mimalloc" } else { "system" };

// SAFETY: every call is passed on to the wrapped allocator unchanged.
unsafe impl<A: GlobalAlloc> GlobalAlloc for Counting<A> {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: the caller's contract is the wrapped allocator's.
        unsafe { self.0.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: as for `alloc`.
        unsafe { self.0.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count(new_size);
        // SAFETY: as for `alloc`.
        unsafe { self.0.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: as for `alloc`.
        unsafe { self.0.dealloc(ptr, layout) }
    }
}

#[inline]
fn count(bytes: usize) {
    if COUNTING.load(Ordering::Relaxed) {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        ALLOCATED.fetch_add(bytes as u64, Ordering::Relaxed);
    }
}

/// Starts counting allocations and their bytes from zero, on every thread.
pub fn start() {
    ALLOCATIONS.store(0, Ordering::Relaxed);
    ALLOCATED.store(0, Ordering::Relaxed);
    COUNTING.store(true, Ordering::SeqCst);
}

/// Stops counting; returns the allocations and bytes counted since [`start`].
pub fn stop() -> (u64, u64) {
    COUNTING.store(false, Ordering::SeqCst);
    (ALLOCATIONS.load(Ordering::Relaxed), ALLOCATED.load(Ordering::Relaxed))
}

/// Stops counting; returns allocations and bytes per iteration over `iterations`.
pub(crate) fn per(iterations: u64) -> (f64, f64) {
    let (allocations, bytes): (u64, u64) = stop();
    let per = |n: u64| -> f64 { n as f64 / iterations as f64 };
    (per(allocations), per(bytes))
}
