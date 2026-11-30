// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Timing: a warm-up, then samples of a calibrated number of iterations, checked after each sample.

use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Samples per case.
pub const SAMPLES: usize = 21;
const WARM_UP: Duration = Duration::from_millis(100);
const SAMPLE: Duration = Duration::from_millis(10);
static FIXED: AtomicU64 = AtomicU64::new(0);

/// Makes every case run one warm-up iteration and one sample of exactly `n`, for counting instructions.
pub fn fix(n: u64) {
    FIXED.store(n, Ordering::Relaxed);
}

/// The fixed iterations per sample, if [`fix`] set them.
pub fn fixed() -> Option<u64> {
    Some(FIXED.load(Ordering::Relaxed)).filter(|n: &u64| *n > 0)
}

/// Nanoseconds per iteration: the median, fastest and slowest of the samples.
pub struct Stats {
    pub median_ns: f64,
    pub min_ns: f64,
    pub max_ns: f64,
    pub samples: usize,
    pub iterations: u64,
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
    stats(times, iterations)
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
    stats(times, iterations)
}

fn per_sample(warm_up: Duration, runs: u64) -> u64 {
    let each: f64 = warm_up.as_nanos() as f64 / runs as f64;
    ((SAMPLE.as_nanos() as f64 / each).ceil() as u64).max(1)
}

fn check(name: &str, expected: &impl Fn(u64) -> u64, i: u64, seen: u64) {
    let want: u64 = expected(i);
    assert_eq!(seen, want, "{name}: iteration {i} observed {seen}, a correct run observes {want}");
}

fn stats(mut times: Vec<f64>, iterations: u64) -> Stats {
    times.sort_by(f64::total_cmp);
    Stats {
        median_ns: times[times.len() / 2],
        min_ns: times[0],
        max_ns: times[times.len() - 1],
        samples: times.len(),
        iterations,
    }
}
