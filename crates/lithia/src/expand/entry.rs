// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What `#[lithia::main]` and `#[lithia::test]` run inside tokio's attribute: the body as a root lithia
//! task (spec §3.5, §6.2).

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::sync::oneshot;

use crate::api::task::{self, Task};

/// Reads the test timeout the workspace harness sets, if any.
fn test_timeout() -> Option<Duration> {
    std::env::var("LITHIA_TEST_TIMEOUT_MS")
        .ok()
        .and_then(|raw: String| raw.trim().parse::<u64>().ok())
        .filter(|ms: &u64| *ms > 0)
        .map(Duration::from_millis)
}

/// Runs an entry's body as a lithia task, so each of its polls is a batch; used by `#[lithia::main]`.
#[doc(hidden)]
pub fn entry<F: Future>(future: F) -> Task<F> {
    task::scope(future)
}

/// Runs a test body as a lithia task, under the harness timeout if set; used by `#[lithia::test]`.
#[doc(hidden)]
pub async fn entry_test<F: Future>(name: &str, future: F) -> F::Output {
    let Some(limit) = test_timeout() else {
        return task::scope(future).await;
    };
    let mut test: Pin<&mut Task<F>> = std::pin::pin!(task::scope(future));
    // Dropped with this future, which ends the timer's thread however the test ends.
    let timer: TestTimeoutWatchdog = start_timeout_watchdog(limit);
    let mut deadline: Option<oneshot::Receiver<()>> = Some(timer.fired);
    let _running: std::sync::mpsc::Sender<()> = timer.running;
    std::future::poll_fn(|cx: &mut Context<'_>| {
        if let Poll::Ready(output) = test.as_mut().poll(cx) {
            return Poll::Ready(output);
        }
        if let Some(receiver) = deadline.as_mut()
            && let Poll::Ready(fired) = Pin::new(receiver).poll(cx)
        {
            if fired.is_ok() {
                panic!("lithia: test `{name}` timed out after {limit:?}");
            }
            // The timer's thread is gone, so nothing times the test out.
            deadline = None;
        }
        Poll::Pending
    })
    .await
}

/// A test's timer: it fires once its limit of real time has passed, and its thread ends as soon as the test does.
struct TestTimeoutWatchdog {
    /// Fires when the limit has passed while the test still runs.
    fired: oneshot::Receiver<()>,
    /// Held while the test runs; dropping it ends the timer's thread.
    running: std::sync::mpsc::Sender<()>,
    /// The timer's thread, which only the tests watch end.
    #[cfg_attr(not(test), allow(dead_code))]
    thread: std::thread::JoinHandle<()>,
}

/// Fires once `limit` of real time has passed, whatever the runtime's clock does, so a test whose clock is paused
/// still times out; its thread waits on the test, not on the clock alone, and ends with it.
fn start_timeout_watchdog(limit: Duration) -> TestTimeoutWatchdog {
    let (fire, fired): (oneshot::Sender<()>, oneshot::Receiver<()>) = oneshot::channel();
    let (running, ended): (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>) = std::sync::mpsc::channel();
    let thread: std::thread::JoinHandle<()> = std::thread::Builder::new()
        .name("lithia-test-timeout".into())
        .spawn(move || {
            if ended.recv_timeout(limit) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                let _ = fire.send(());
            }
        })
        .expect("lithia: cannot start the test timeout's thread");
    TestTimeoutWatchdog { fired, running, thread }
}

/// Stands in for tokio's `Builder::start_paused` where tokio's `test-util` feature is off, so a
/// `start_paused` in tokio's attribute names lithia's feature; tokio's own method wins where it exists.
#[doc(hidden)]
pub trait MethodResolutionStartPaused {
    /// Never compiles: no type is `HasTestUtil`.
    fn start_paused<P: HasTestUtil>(&mut self, paused: P) -> &mut Self;
}

impl MethodResolutionStartPaused for tokio::runtime::Builder {
    fn start_paused<P: HasTestUtil>(&mut self, _: P) -> &mut Self {
        self
    }
}

/// Implemented by nothing, so a call of [`MethodResolutionStartPaused::start_paused`] names lithia's `test-util`
/// feature.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`start_paused` needs lithia's `test-util` feature",
    label = "tokio's attribute pauses the clock here",
    note = "add `features = [\"test-util\"]` to the lithia dependency; it turns on tokio's `test-util`, which controls the clock"
)]
pub trait HasTestUtil {}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    #[test]
    fn a_tests_timer_thread_ends_with_the_test_not_with_its_limit() {
        let timer: super::TestTimeoutWatchdog = super::start_timeout_watchdog(Duration::from_secs(3600));
        drop(timer.running);
        // An hour's limit: the thread ends only because the test did, which it is given ten seconds to see.
        let waited: Instant = Instant::now();
        while !timer.thread.is_finished() && waited.elapsed() < Duration::from_secs(10) {
            std::thread::yield_now();
        }
        assert!(timer.thread.is_finished(), "the timer's thread outlived its test");
        assert!(timer.fired.blocking_recv().is_err(), "a test that ended is not timed out");
    }

    #[test]
    fn a_tests_timer_fires_once_its_limit_has_passed() {
        let timer: super::TestTimeoutWatchdog = super::start_timeout_watchdog(Duration::from_millis(1));
        assert!(timer.fired.blocking_recv().is_ok());
        drop(timer.running);
    }

    #[test]
    fn the_test_timeout_comes_from_the_environment() {
        // `.cargo/config.toml` sets 20 000 ms for every test this workspace runs.
        if std::env::var("LITHIA_TEST_TIMEOUT_MS").as_deref() == Ok("20000") {
            assert_eq!(super::test_timeout(), Some(std::time::Duration::from_millis(20_000)));
        }
    }
}
