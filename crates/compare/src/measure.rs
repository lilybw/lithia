// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Timing: a warm-up, then samples of a calibrated number of iterations, checked after each sample;
//! then iterations timed one by one for the tail, and iterations whose allocations are counted.

use std::alloc::{GlobalAlloc, Layout};
use std::hint::black_box;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Samples per case.
pub const SAMPLES: usize = 21;
const WARM_UP: Duration = Duration::from_millis(100);
const SAMPLE: Duration = Duration::from_millis(10);
/// Iterations timed one by one, at most, and the time after which the pass stops early.
const TAIL: usize = 2_000;
const TAIL_TIME: Duration = Duration::from_millis(300);
/// Iterations whose allocations are counted, at most; as many as one sample takes, and at least 3.
const COUNTED: u64 = 50;
static FIXED: AtomicU64 = AtomicU64::new(0);
static COUNTING: AtomicBool = AtomicBool::new(false);
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
static ALLOCATED: AtomicU64 = AtomicU64::new(0);

/// An allocator that counts allocations and their bytes, on every thread, while a count is on.
pub struct Counting<A>(pub A);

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

fn count(bytes: usize) {
    if COUNTING.load(Ordering::Relaxed) {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        ALLOCATED.fetch_add(bytes as u64, Ordering::Relaxed);
    }
}

/// Starts counting allocations from zero.
fn count_from_zero() {
    ALLOCATIONS.store(0, Ordering::Relaxed);
    ALLOCATED.store(0, Ordering::Relaxed);
    COUNTING.store(true, Ordering::SeqCst);
}

/// Stops counting; returns allocations and bytes per iteration over `iterations`.
fn allocations_per(iterations: u64) -> (f64, f64) {
    COUNTING.store(false, Ordering::SeqCst);
    let per = |n: u64| -> f64 { n as f64 / iterations as f64 };
    (per(ALLOCATIONS.load(Ordering::Relaxed)), per(ALLOCATED.load(Ordering::Relaxed)))
}

/// Makes every case run one warm-up iteration and one sample of exactly `n`, for counting instructions.
pub fn fix(n: u64) {
    FIXED.store(n, Ordering::Relaxed);
}

/// The fixed iterations per sample, if [`fix`] set them.
pub fn fixed() -> Option<u64> {
    Some(FIXED.load(Ordering::Relaxed)).filter(|n: &u64| *n > 0)
}

/// Nanoseconds per iteration: the median, fastest and slowest of the samples; the tail of single
/// iterations; and the allocations an iteration makes. Tail and allocations are left out with `--fixed`.
pub struct Stats {
    pub median_ns: f64,
    pub min_ns: f64,
    pub max_ns: f64,
    pub samples: usize,
    pub iterations: u64,
    pub tail: Option<Tail>,
    pub allocations: Option<(f64, f64)>,
}

/// Single iterations timed one by one: how many, and their median, 99th and 99.9th percentile and slowest.
pub struct Tail {
    pub iterations: usize,
    pub p50_ns: f64,
    pub p99_ns: f64,
    pub p999_ns: f64,
    pub max_ns: f64,
}

fn tail(mut times: Vec<f64>) -> Tail {
    times.sort_by(f64::total_cmp);
    let at = |q: f64| -> f64 { times[((times.len() as f64 * q).ceil() as usize).clamp(1, times.len()) - 1] };
    Tail { iterations: times.len(), p50_ns: at(0.5), p99_ns: at(0.99), p999_ns: at(0.999), max_ns: at(1.0) }
}

/// Times `step(i)`, which writes for iteration `i` and returns what it observed.
pub fn sync(name: &str, expected: impl Fn(u64) -> u64, mut step: impl FnMut(u64) -> u64) -> Stats {
    let mut i: u64 = 0;
    let started: Instant = Instant::now();
    let mut warm: u64 = 0;
    while warm < 1 || (fixed().is_none() && (warm < 3 || started.elapsed() < WARM_UP)) {
        i += 1;
        check(name, &expected, i, step(i));
        warm += 1;
    }
    let iterations: u64 = fixed().unwrap_or_else(|| per_sample(started.elapsed(), warm));
    let samples: usize = if fixed().is_some() { 1 } else { SAMPLES };
    let mut times: Vec<f64> = Vec::with_capacity(samples);
    for _ in 0..samples {
        let start: Instant = Instant::now();
        let mut seen: u64 = 0;
        for _ in 0..iterations {
            i += 1;
            seen = black_box(step(black_box(i)));
        }
        times.push(start.elapsed().as_nanos() as f64 / iterations as f64);
        check(name, &expected, i, seen);
    }
    if fixed().is_some() {
        return stats(times, iterations, None, None);
    }
    let mut singles: Vec<f64> = Vec::with_capacity(TAIL);
    let started: Instant = Instant::now();
    while singles.len() < TAIL && (singles.len() < 10 || started.elapsed() < TAIL_TIME) {
        i += 1;
        let start: Instant = Instant::now();
        let seen: u64 = black_box(step(black_box(i)));
        singles.push(start.elapsed().as_nanos() as f64);
        check(name, &expected, i, seen);
    }
    let counted: u64 = iterations.clamp(3, COUNTED);
    count_from_zero();
    let mut seen: u64 = 0;
    for _ in 0..counted {
        i += 1;
        seen = black_box(step(black_box(i)));
    }
    let allocations: (f64, f64) = allocations_per(counted);
    check(name, &expected, i, seen);
    stats(times, iterations, Some(tail(singles)), Some(allocations))
}

/// As [`sync`], for a step that awaits.
pub async fn asynchronous(name: &str, expected: impl Fn(u64) -> u64, mut step: impl AsyncFnMut(u64) -> u64) -> Stats {
    let mut i: u64 = 0;
    let started: Instant = Instant::now();
    let mut warm: u64 = 0;
    while warm < 1 || (fixed().is_none() && (warm < 3 || started.elapsed() < WARM_UP)) {
        i += 1;
        check(name, &expected, i, step(i).await);
        warm += 1;
    }
    let iterations: u64 = fixed().unwrap_or_else(|| per_sample(started.elapsed(), warm));
    let samples: usize = if fixed().is_some() { 1 } else { SAMPLES };
    let mut times: Vec<f64> = Vec::with_capacity(samples);
    for _ in 0..samples {
        let start: Instant = Instant::now();
        let mut seen: u64 = 0;
        for _ in 0..iterations {
            i += 1;
            seen = black_box(step(black_box(i)).await);
        }
        times.push(start.elapsed().as_nanos() as f64 / iterations as f64);
        check(name, &expected, i, seen);
    }
    if fixed().is_some() {
        return stats(times, iterations, None, None);
    }
    let mut singles: Vec<f64> = Vec::with_capacity(TAIL);
    let started: Instant = Instant::now();
    while singles.len() < TAIL && (singles.len() < 10 || started.elapsed() < TAIL_TIME) {
        i += 1;
        let start: Instant = Instant::now();
        let seen: u64 = black_box(step(black_box(i)).await);
        singles.push(start.elapsed().as_nanos() as f64);
        check(name, &expected, i, seen);
    }
    let counted: u64 = iterations.clamp(3, COUNTED);
    count_from_zero();
    let mut seen: u64 = 0;
    for _ in 0..counted {
        i += 1;
        seen = black_box(step(black_box(i)).await);
    }
    let allocations: (f64, f64) = allocations_per(counted);
    check(name, &expected, i, seen);
    stats(times, iterations, Some(tail(singles)), Some(allocations))
}

fn per_sample(warm_up: Duration, runs: u64) -> u64 {
    let each: f64 = warm_up.as_nanos() as f64 / runs as f64;
    ((SAMPLE.as_nanos() as f64 / each).ceil() as u64).max(1)
}

fn check(name: &str, expected: &impl Fn(u64) -> u64, i: u64, seen: u64) {
    let want: u64 = expected(i);
    assert_eq!(seen, want, "{name}: iteration {i} observed {seen}, a correct run observes {want}");
}

fn stats(mut times: Vec<f64>, iterations: u64, tail: Option<Tail>, allocations: Option<(f64, f64)>) -> Stats {
    times.sort_by(f64::total_cmp);
    Stats {
        median_ns: times[times.len() / 2],
        min_ns: times[0],
        max_ns: times[times.len() - 1],
        samples: times.len(),
        iterations,
        tail,
        allocations,
    }
}
