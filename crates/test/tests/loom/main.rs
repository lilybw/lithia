// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Loom models of the scheduling protocol over the validation cases (spec §11.4 step 8).
//! `RUSTFLAGS="--cfg lithia_loom" cargo test -p lithia-test --test loom --release`; bound: `LOOM_MAX_PREEMPTIONS`.

#![cfg(lithia_loom)]
#![allow(clippy::type_complexity)]

mod async_block;
mod cases;
mod creation;
mod disposal;
mod flicker;
mod keyed;
mod last_emission;
mod lifetime;
mod loads;
mod outputs;
mod propagation;
mod sub_nodes;
mod values;
mod waiting_input;
mod wakes;
mod writer;

use lithia::__private::model::{self, ModelScope};
use lithia::{DerivedHandle, SourceHandle, State, node};
use loom::sync::Arc;
use loom::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Silences panics the models cause on purpose, which the run wrapper catches: loom's threads have stacks of 32 KiB, and
/// printing a backtrace there overflows one on Windows.
fn quiet_expected_panics() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let default: Box<dyn Fn(&std::panic::PanicHookInfo<'_>) + Sync + Send + 'static> = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info: &std::panic::PanicHookInfo<'_>| {
            let message: String = info.to_string();
            let expected: bool = ["attempt to divide by zero", "read of a disposed node", "panics on purpose"]
                .iter()
                .any(|text: &&str| message.contains(text));
            if !expected {
                default(info);
            }
        }));
    });
}

/// Explores every interleaving of `f` within the preemption bound; prints how many.
fn check(f: impl Fn() + Sync + Send + 'static) {
    explore(0..=usize::MAX, f);
}

/// As `check`, with a preemption bound of `least` or more, for a race that a lower one does not reach.
fn check_with_preemptions(least: usize, f: impl Fn() + Sync + Send + 'static) {
    explore(least..=usize::MAX, f);
}

/// As `check`, with a preemption bound of `most` or less where the fast path is off, for a model that takes hours there.
fn check_slow_path_up_to(most: usize, f: impl Fn() + Sync + Send + 'static) {
    let slow: bool = std::env::var("LITHIA_LOOM_FAST_PATH").is_ok_and(|path: String| path == "off");
    explore(0..=if slow { most } else { usize::MAX }, f);
}

fn explore(bounds: std::ops::RangeInclusive<usize>, f: impl Fn() + Sync + Send + 'static) {
    quiet_expected_panics();
    let mut builder: loom::model::Builder = loom::model::Builder::new();
    builder.preemption_bound = Some(builder.preemption_bound.unwrap_or(3).clamp(*bounds.start(), *bounds.end()));
    builder.max_branches = 1_000_000;
    let executions: std::sync::Arc<std::sync::atomic::AtomicUsize> = Default::default();
    let counter: std::sync::Arc<std::sync::atomic::AtomicUsize> = executions.clone();
    builder.check(move || {
        counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        model::reset();
        f();
        model::assert_all_freed();
    });
    eprintln!("explored {} interleavings", executions.load(std::sync::atomic::Ordering::Relaxed));
}

/// Runs `f` with one worker thread polling runs next to the model's main thread.
fn with_worker(f: impl FnOnce()) {
    let stop: Arc<AtomicBool> = Arc::new(AtomicBool::new(false));
    let worker: loom::thread::JoinHandle<()> = {
        let stop: Arc<AtomicBool> = stop.clone();
        loom::thread::spawn(move || model::work_until(&stop))
    };
    f();
    stop.store(true, Ordering::SeqCst);
    worker.join().unwrap();
}

/// Polls `polls` tasks on a thread of its own, as a worker does.
fn worker(polls: u32) -> loom::thread::JoinHandle<()> {
    loom::thread::spawn(move || {
        for _ in 0..polls {
            let _: bool = model::run_one();
        }
    })
}

/// Shut until it is opened, for good; what awaits it stays parked, where `WaitFor` would be polled again. `std`'s lock,
/// as it decides nothing loom should reorder: a body polled as it opens sees it open or is woken.
#[derive(Clone, Default)]
struct Gate(std::sync::Arc<std::sync::Mutex<(bool, Vec<std::task::Waker>)>>);

impl Gate {
    fn open(&self) {
        let waiting: Vec<std::task::Waker> = {
            let mut gate: std::sync::MutexGuard<'_, (bool, Vec<std::task::Waker>)> = self.0.lock().unwrap();
            gate.0 = true;
            std::mem::take(&mut gate.1)
        };
        for waker in waiting {
            waker.wake();
        }
    }

    fn passed(&self) -> Passed {
        Passed(self.clone())
    }
}

/// Ready once its gate is open.
struct Passed(Gate);

impl std::future::Future for Passed {
    type Output = ();

    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        let mut gate: std::sync::MutexGuard<'_, (bool, Vec<std::task::Waker>)> = self.0.0.lock().unwrap();
        if gate.0 {
            return std::task::Poll::Ready(());
        }
        gate.1.push(cx.waker().clone());
        std::task::Poll::Pending
    }
}

/// Spins until `flag` is set, letting loom schedule other threads.
fn wait_for(flag: &AtomicBool) {
    while !flag.load(Ordering::SeqCst) {
        loom::thread::yield_now();
    }
}

/// Suspends once, then completes: an async body's `.await` on something not yet ready.
struct SuspendOnce(bool);

impl std::future::Future for SuspendOnce {
    type Output = ();

    fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        if self.0 {
            return std::task::Poll::Ready(());
        }
        self.0 = true;
        cx.waker().wake_by_ref();
        std::task::Poll::Pending
    }
}

/// Pending until `flag` is set, yielding to loom while it waits.
struct WaitFor(Arc<AtomicBool>);

impl std::future::Future for WaitFor {
    type Output = ();

    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        if self.0.load(Ordering::SeqCst) {
            return std::task::Poll::Ready(());
        }
        loom::thread::yield_now();
        cx.waker().wake_by_ref();
        std::task::Poll::Pending
    }
}
