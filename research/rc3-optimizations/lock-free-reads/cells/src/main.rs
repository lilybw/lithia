// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! One read of a `u64` through each candidate cell of O19, BASE's first, and its handle dropped.
//! `lithia-cells time READS REPEATS` prints nanoseconds per read at one and two reading threads;
//! `lithia-cells count CELL READS` only reads, for callgrind to count.

use std::hint::black_box;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering, fence};
use std::time::Instant;

use arc_swap::ArcSwapOption;
use crossbeam_epoch as epoch;

/// The cells, in the order the results list them.
const CELLS: [&str; 7] = ["base", "borrow", "arc-swap", "arc-swap-guard", "epoch", "epoch-borrow", "word"];

/// A cell holding one `u64`, read the way one candidate reads it.
trait Cell: Send + Sync {
    fn read(&self) -> u64;
}

/// BASE: a recursive reader-writer lock over an `Arc`, cloned under the read lock.
struct Base(parking_lot::RecursiveRwLock<Option<Arc<u64>>>);

impl Cell for Base {
    #[inline(never)]
    fn read(&self) -> u64 {
        let value: Option<Arc<u64>> = self.0.read().clone();
        value.map_or(0, |value: Arc<u64>| *value)
    }
}

/// (b): the same lock, the value borrowed under it, as `with` reads it.
struct Borrow(parking_lot::RecursiveRwLock<Option<Arc<u64>>>);

impl Cell for Borrow {
    #[inline(never)]
    fn read(&self) -> u64 {
        self.0.read().as_deref().copied().unwrap_or(0)
    }
}

/// (c), hazard-like: `arc-swap`'s debts, the `Arc` cloned out.
struct Swap(ArcSwapOption<u64>);

impl Cell for Swap {
    #[inline(never)]
    fn read(&self) -> u64 {
        self.0.load_full().map_or(0, |value: Arc<u64>| *value)
    }
}

/// (b) with (c): `arc-swap`'s guard, the value borrowed under its debt.
struct SwapGuard(ArcSwapOption<u64>);

impl Cell for SwapGuard {
    #[inline(never)]
    fn read(&self) -> u64 {
        self.0.load().as_deref().copied().unwrap_or(0)
    }
}

/// (c), epoch-based: `crossbeam-epoch`, pinned, the `Arc` cloned out.
struct Epoch(epoch::Atomic<Arc<u64>>);

impl Cell for Epoch {
    #[inline(never)]
    fn read(&self) -> u64 {
        let guard: epoch::Guard = epoch::pin();
        let shared: epoch::Shared<'_, Arc<u64>> = self.0.load(Ordering::Acquire, &guard);
        // SAFETY: the pointer is never retired while the program runs.
        let value: Arc<u64> = Arc::clone(unsafe { shared.deref() });
        drop(guard);
        *value
    }
}

/// (b) with (c): `crossbeam-epoch`, pinned, the value borrowed.
struct EpochBorrow(epoch::Atomic<Arc<u64>>);

impl Cell for EpochBorrow {
    #[inline(never)]
    fn read(&self) -> u64 {
        let guard: epoch::Guard = epoch::pin();
        let shared: epoch::Shared<'_, Arc<u64>> = self.0.load(Ordering::Acquire, &guard);
        // SAFETY: as above.
        **unsafe { shared.deref() }
    }
}

/// (a): the branch's word cell, a sequence lock over one word.
struct Word {
    count: AtomicU64,
    word: AtomicU64,
}

impl Cell for Word {
    #[inline(never)]
    fn read(&self) -> u64 {
        loop {
            let before: u64 = self.count.load(Ordering::Acquire);
            if before & 1 == 0 {
                let word: u64 = self.word.load(Ordering::Relaxed);
                fence(Ordering::Acquire);
                if self.count.load(Ordering::Relaxed) == before {
                    return word;
                }
            }
            std::hint::spin_loop();
        }
    }
}

fn make(name: &str) -> Arc<dyn Cell> {
    let value: Arc<u64> = Arc::new(7);
    match name {
        "base" => Arc::new(Base(parking_lot::RecursiveRwLock::new(Some(value)))),
        "borrow" => Arc::new(Borrow(parking_lot::RecursiveRwLock::new(Some(value)))),
        "arc-swap" => Arc::new(Swap(ArcSwapOption::new(Some(value)))),
        "arc-swap-guard" => Arc::new(SwapGuard(ArcSwapOption::new(Some(value)))),
        "epoch" => Arc::new(Epoch(epoch::Atomic::new(value))),
        "epoch-borrow" => Arc::new(EpochBorrow(epoch::Atomic::new(value))),
        "word" => Arc::new(Word { count: AtomicU64::new(0), word: AtomicU64::new(7) }),
        other => panic!("no cell {other}"),
    }
}

/// Reads `cell` `reads` times on each of `threads` threads at once; nanoseconds per read, the slowest thread's.
fn time(cell: &Arc<dyn Cell>, reads: u64, threads: usize) -> f64 {
    let start: Arc<std::sync::Barrier> = Arc::new(std::sync::Barrier::new(threads));
    let handles: Vec<std::thread::JoinHandle<f64>> = (0..threads)
        .map(|_: usize| -> std::thread::JoinHandle<f64> {
            let (cell, start): (Arc<dyn Cell>, Arc<std::sync::Barrier>) = (cell.clone(), start.clone());
            std::thread::spawn(move || -> f64 {
                start.wait();
                let began: Instant = Instant::now();
                let mut sum: u64 = 0;
                for _ in 0..reads {
                    sum = sum.wrapping_add(black_box(&*cell).read());
                }
                black_box(sum);
                began.elapsed().as_nanos() as f64 / reads as f64
            })
        })
        .collect();
    handles.into_iter().map(|h: std::thread::JoinHandle<f64>| h.join().expect("a reader")).fold(0.0, f64::max)
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("count") => {
            let cell: Arc<dyn Cell> = make(&args[2]);
            let reads: u64 = args[3].parse().expect("a count of reads");
            let mut sum: u64 = 0;
            for _ in 0..reads {
                sum = sum.wrapping_add(black_box(&*cell).read());
            }
            black_box(sum);
        }
        Some("time") => {
            let reads: u64 = args[2].parse().expect("a count of reads");
            let repeats: usize = args[3].parse().expect("a count of repeats");
            println!("cell\tthreads\tns per read (median)\tfastest\tslowest");
            for threads in [1, 2] {
                for name in CELLS {
                    let cell: Arc<dyn Cell> = make(name);
                    time(&cell, reads / 10, threads);
                    let samples: Vec<f64> = (0..repeats).map(|_: usize| -> f64 { time(&cell, reads, threads) }).collect();
                    let (fastest, slowest): (f64, f64) =
                        (samples.iter().copied().fold(f64::MAX, f64::min), samples.iter().copied().fold(0.0, f64::max));
                    println!("{name}\t{threads}\t{:.2}\t{fastest:.2}\t{slowest:.2}", median(samples));
                }
            }
        }
        _ => eprintln!("lithia-cells time READS REPEATS | count CELL READS"),
    }
}
