// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Input that waits for a run which awaits: it holds no propagation window open, so `flush` returns, and the node
//! reruns on it once that run has emitted or ended (spec §7.2, §7.3 item 4, §11.3).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use lithia::{DerivedHandle, SourceHandle, State, node};
use lithia_test::{Captured, events, until};
use tokio::sync::watch;

/// Shut until it is opened, for good.
#[derive(Clone)]
struct Gate(Arc<watch::Sender<bool>>);

impl Gate {
    fn shut() -> Gate {
        Gate(Arc::new(watch::channel(false).0))
    }

    fn open(&self) {
        self.0.send_replace(true);
    }

    async fn passed(&self) {
        let mut opened: watch::Receiver<bool> = self.0.subscribe();
        opened.wait_for(|open: &bool| *open).await.expect("a gate outlives its bodies");
    }

    /// Holds the thread until it opens, as a body that awaits nothing does; false once `limit` has passed.
    fn blocks_for(&self, limit: Duration) -> bool {
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current()
                .block_on(async { tokio::time::timeout(limit, self.passed()).await.is_ok() })
        })
    }
}

/// What bodies noted, in order.
#[derive(Clone, Default)]
struct Notes<T>(Arc<Mutex<Vec<T>>>);

impl<T: Clone> Notes<T> {
    fn add(&self, note: T) {
        self.0.lock().unwrap().push(note);
    }

    fn all(&self) -> Vec<T> {
        self.0.lock().unwrap().clone()
    }
}

/// Flushes, and fails rather than hang if that waits for what only the test lets go on.
async fn flushed(after: &str) {
    let returned: Result<(), tokio::time::error::Elapsed> =
        tokio::time::timeout(Duration::from_secs(10), lithia::flush()).await;
    assert!(returned.is_ok(), "`flush` waited for an async result after {after}");
}

#[lithia::test]
async fn flush_returns_while_input_waits_for_a_run_that_took_over() {
    let gate: Gate = Gate::shut();
    let (starts, seen): (Notes<u32>, Notes<u32>) = (Notes::default(), Notes::default());
    let p: SourceHandle<u32> = node!(1);
    let h: DerivedHandle<u32> = node!(async |p| {
        let value: u32 = *p.get();
        starts.add(value);
        gate.passed().await;
        value
    });
    let _child: DerivedHandle<()> = node!(|h| seen.add(*h.get()));
    flushed("its creation").await;
    // The run at 2 takes over from the one at 1; 3 and 4 wait for it.
    for value in 2..=4u32 {
        p.set(value);
        flushed(&format!("{value}")).await;
    }
    assert_eq!(starts.all(), [1, 2]);
    assert_eq!(*h.node.state().get(), State::Pending);
    gate.open();
    lithia::testing::settled(&h).await;
    assert_eq!(starts.all(), [1, 2, 4], "what waited coalesces into one rerun");
    assert_eq!(*h.get(), 4);
    assert_eq!(seen.all().split_off(1), [2, 4], "the child sees each value once, the last one last");
}

#[lithia::test]
async fn flush_returns_while_a_reflow_waits_for_a_run() {
    let gate: Gate = Gate::shut();
    let (starts, seen): (Notes<u32>, Notes<u32>) = (Notes::default(), Notes::default());
    let p: SourceHandle<u32> = node!(1);
    let h: DerivedHandle<u32> = node!(async |p| {
        starts.add(*p.get());
        gate.passed().await;
        starts.all().len() as u32
    });
    let _child: DerivedHandle<()> = node!(|h| seen.add(*h.get()));
    flushed("its creation").await;
    lithia::reflow(&h);
    flushed("a reflow").await;
    lithia::reflow(&h);
    flushed("another").await;
    assert_eq!(starts.all(), [1], "a reflow supersedes nothing");
    gate.open();
    lithia::testing::settled(&h).await;
    assert_eq!(starts.all(), [1, 1], "the reflows run once, after the run has ended");
    assert_eq!(*h.get(), 2);
    // Each reflow reruns the child as its propagation window settles, and each item that changed does again.
    assert_eq!(seen.all(), [0, 0, 0, 1, 2]);
}

#[lithia::test]
async fn a_write_after_a_reflow_that_waits_reruns_once_for_both() {
    let gate: Gate = Gate::shut();
    let starts: Notes<u32> = Notes::default();
    let p: SourceHandle<u32> = node!(1);
    let h: DerivedHandle<u32> = node!(async |p| {
        let value: u32 = *p.get();
        starts.add(value);
        gate.passed().await;
        value
    });
    flushed("its creation").await;
    lithia::reflow(&h);
    flushed("a reflow").await;
    p.set(2);
    flushed("a write").await;
    gate.open();
    lithia::testing::settled(&h).await;
    assert_eq!((starts.all(), *h.get()), (vec![1, 2], 2));
}

#[lithia::test]
async fn input_that_waits_supersedes_a_run_once_it_has_emitted() {
    let gate: Gate = Gate::shut();
    let (starts, seen): (Notes<u32>, Notes<u32>) = (Notes::default(), Notes::default());
    let p: SourceHandle<u32> = node!(1);
    let host = node!(async |p| (out: u32 { init: 0 }) {
        let value: u32 = *p.get();
        starts.add(value);
        gate.passed().await;
        emit { out: value };
        std::future::pending::<()>().await;
    });
    let _reader: DerivedHandle<()> = node!(|host.out| seen.add(*host.out.get()));
    flushed("its creation").await;
    for value in 2..=4u32 {
        p.set(value);
        flushed(&format!("{value}")).await;
    }
    lithia::reflow(&host);
    flushed("a reflow").await;
    assert_eq!(starts.all(), [1, 2]);
    gate.open();
    lithia_test::until(|| seen.all().last() == Some(&4)).await;
    assert_eq!(starts.all(), [1, 2, 4]);
    let emitted: Vec<u32> = seen.all().into_iter().filter(|out: &u32| *out != 0).collect();
    assert_eq!(emitted, [2, 4]);
    lithia::dispose(&host);
}

#[lithia::test]
async fn flush_still_waits_for_every_synchronous_rerun_beside_input_that_waits() {
    let gate: Gate = Gate::shut();
    let p: SourceHandle<u32> = node!(1);
    let h: DerivedHandle<u32> = node!(async |p| {
        let value: u32 = *p.get();
        gate.passed().await;
        value
    });
    let doubled: DerivedHandle<u32> = node!(|p| *p.get() * 2);
    let joined: Notes<(u32, u32)> = Notes::default();
    let _join: DerivedHandle<()> = node!(|h, doubled| joined.add((*h.get(), *doubled.get())));
    flushed("its creation").await;
    for value in 2..=5u32 {
        p.set(value);
        flushed(&format!("{value}")).await;
        assert_eq!(joined.all().last(), Some(&(0, value * 2)), "`flush` returned before the join ran");
    }
    gate.open();
    lithia::testing::settled(&h).await;
    assert_eq!(joined.all().split_off(5), [(2, 10), (5, 10)]);
}

#[lithia::test]
async fn a_body_that_flushes_does_not_wait_for_input_that_waits() {
    let gate: Gate = Gate::shut();
    let (starts, flushes): (Notes<u32>, Notes<u32>) = (Notes::default(), Notes::default());
    let (p, k): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(1));
    let h: DerivedHandle<u32> = node!(async |p| {
        let value: u32 = *p.get();
        starts.add(value);
        gate.passed().await;
        value
    });
    let _writer: DerivedHandle<()> = node!(async |k| {
        let value: u32 = *k.get();
        p.set(value);
        lithia::flush().await;
        flushes.add(value);
    });
    for value in 1..=4u32 {
        k.set(value);
        flushed(&format!("{value}")).await;
        lithia_test::until(|| flushes.all().last() == Some(&value)).await;
    }
    assert_eq!(starts.all(), [1, 2]);
    gate.open();
    lithia::testing::settled(&h).await;
    assert_eq!((starts.all(), *h.get()), (vec![1, 2, 4], 4));
}

/// The run's write of its own input is cut, and its cut rerun waits for the run itself, which awaits its `flush`.
#[lithia::test]
async fn a_run_that_took_over_flushes_a_write_of_its_own_input() {
    let gate: Gate = Gate::shut();
    let starts: Notes<u32> = Notes::default();
    let p: SourceHandle<u32> = node!(1);
    let h: DerivedHandle<u32> = node!(async |p| {
        let value: u32 = *p.get();
        starts.add(value);
        gate.passed().await;
        if value == 2 {
            p.set(5);
            lithia::flush().await;
        }
        value
    });
    flushed("its creation").await;
    p.set(2);
    flushed("2").await;
    gate.open();
    lithia_test::until(|| *h.get() == 5).await;
    assert_eq!(starts.all(), [1, 2, 5]);
}

#[lithia::test]
async fn a_deferred_function_does_not_wait_for_input_that_waits() {
    let gate: Gate = Gate::shut();
    let (starts, deferred): (Notes<u32>, Notes<Vec<u32>>) = (Notes::default(), Notes::default());
    let p: SourceHandle<u32> = node!(1);
    let h: DerivedHandle<u32> = node!(async |p| {
        let value: u32 = *p.get();
        starts.add(value);
        gate.passed().await;
        value
    });
    flushed("its creation").await;
    p.set(2);
    flushed("2").await;
    p.set(3);
    let (at_defer, started): (Notes<Vec<u32>>, Notes<u32>) = (deferred.clone(), starts.clone());
    lithia::defer(move || at_defer.add(started.all()));
    flushed("3 and a deferred function").await;
    assert_eq!(deferred.all(), [[1, 2]], "it ran before the node started on the write");
    gate.open();
    lithia::testing::settled(&h).await;
    assert_eq!(*h.get(), 3);
}

#[lithia::test]
async fn a_whole_batches_node_reruns_once_on_all_that_waited() {
    let gate: Gate = Gate::shut();
    let starts: Notes<(u32, u32)> = Notes::default();
    let (a, b): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(1));
    let sum: DerivedHandle<u32> = node!(
        async |a, b| {
            let (left, right): (u32, u32) = (*a.get(), *b.get());
            starts.add((left, right));
            gate.passed().await;
            left + right
        },
        { batches: WHOLE }
    );
    flushed("its creation").await;
    a.set(2);
    flushed("the write a run takes over on").await;
    a.set(3);
    flushed("a first write that waits").await;
    b.set(4);
    flushed("a second").await;
    assert_eq!(starts.all(), [(1, 1), (2, 1)]);
    gate.open();
    lithia::testing::settled(&sum).await;
    assert_eq!((starts.all(), *sum.get()), (vec![(1, 1), (2, 1), (3, 4)], 7));
}

/// Input that never pauses keeps a `batches: WHOLE` node from running, and it runs once as the input pauses.
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 2))]
async fn a_whole_batches_node_waits_for_as_long_as_input_keeps_reaching_it() {
    let gate: Gate = Gate::shut();
    let starts: Notes<(u32, u32)> = Notes::default();
    let (a, b): (SourceHandle<u32>, SourceHandle<u32>) = (node!(0), node!(0));
    let held: Gate = gate.clone();
    // A body that holds its thread keeps `b`'s propagation window on its way to the join.
    let slow: DerivedHandle<u32> = node!(|b| {
        let value: u32 = *b.get();
        if value > 0 {
            assert!(held.blocks_for(Duration::from_secs(30)), "the gate stayed shut");
        }
        value * 10
    });
    let join: DerivedHandle<u32> = node!(
        |a, slow| {
            starts.add((*a.get(), *slow.get()));
            *a.get() + *slow.get()
        },
        { batches: WHOLE }
    );
    flushed("its creation").await;
    b.set(1);
    // Each write is a propagation window of its own, which becomes ready at the join while `b`'s is on its way.
    for value in 1..=200u32 {
        a.set(value);
        tokio::task::yield_now().await;
    }
    assert_eq!(starts.all(), [(0, 0)]);
    gate.open();
    until(|| *join.get() == 210).await;
    flushed("the pause").await;
    assert_eq!(starts.all(), [(0, 0), (200, 10)]);
}

/// The rerun its cut brings waits beside a write from outside: one run serves both, and leaves alone what it wrote.
#[lithia::test]
async fn a_cut_writer_reruns_once_with_the_input_that_waited() {
    let gate: Gate = Gate::shut();
    let starts: Notes<u32> = Notes::default();
    let p: SourceHandle<u32> = node!(0);
    let h: DerivedHandle<u32> = node!(async |p| {
        let value: u32 = *p.get();
        starts.add(value);
        gate.passed().await;
        if value > 0 {
            p.set(value + 10); // always writes: only a rerun that leaves its write alone ends the loop
        }
        tokio::task::yield_now().await;
        value
    });
    flushed("its creation").await;
    p.set(1);
    flushed("1").await;
    p.set(2);
    flushed("2").await;
    gate.open();
    lithia::testing::settled(&h).await;
    assert_eq!((starts.all(), *p.get(), *h.get()), (vec![0, 1, 11], 11, 11));
}

#[lithia::test]
async fn disposing_a_node_drops_the_input_that_waits() {
    let gate: Gate = Gate::shut();
    let starts: Notes<u32> = Notes::default();
    let p: SourceHandle<u32> = node!(1);
    let h: DerivedHandle<u32> = node!(async |p| {
        let value: u32 = *p.get();
        starts.add(value);
        gate.passed().await;
        value
    });
    flushed("its creation").await;
    for value in 2..=3u32 {
        p.set(value);
        flushed(&format!("{value}")).await;
    }
    lithia::dispose(&h);
    gate.open();
    p.set(4);
    flushed("its disposal").await;
    lithia::testing::settled(&p).await;
    assert_eq!(starts.all(), [1, 2]);
}

#[lithia::test]
async fn a_node_whose_parent_failed_while_input_waited_reruns_on_it_once_that_recovers() {
    let gate: Gate = Gate::shut();
    let starts: Notes<u32> = Notes::default();
    let (p, n): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(0));
    let checked: DerivedHandle<u32> = node!(|n| {
        assert!(*n.get() != 1, "refused");
        0
    });
    let h: DerivedHandle<u32> = node!(
        async |p, checked| {
            let value: u32 = *p.get() + *checked.get();
            starts.add(value);
            gate.passed().await;
            value
        },
        { resilience: NONE }
    );
    flushed("its creation").await;
    for value in 2..=3u32 {
        p.set(value);
        flushed(&format!("{value}")).await;
    }
    n.set(1);
    flushed("its parent's failure").await;
    assert_eq!(*h.node.state().get(), State::Failed);
    n.set(2);
    flushed("its parent's recovery").await;
    gate.open();
    lithia::testing::settled(&h).await;
    assert_eq!((starts.all(), *h.get()), (vec![1, 2, 3], 3));
}

/// How many events so far tell of a cut and hold `writer`, a cut writer's field.
pub(crate) fn cuts(writer: &str) -> usize {
    let events: Arc<Mutex<Vec<Captured>>> = events();
    let events: std::sync::MutexGuard<'_, Vec<Captured>> = events.lock().unwrap();
    events.iter().filter(|event: &&Captured| event.text.contains("a cycle cut") && event.text.contains(writer)).count()
}

/// A reader reflows an async node as its input changes, and the node writes that input, a cycle: the node reruns on the
/// reader's chain, so its write reruns the reader no more, however the run it waited for ended (rule 6, spec §7.4).
#[lithia::test]
async fn a_cycle_through_input_that_waits_ends_where_it_began() {
    for superseded in [false, true] {
        let gate: Gate = Gate::shut();
        let (starts, reads): (Notes<u32>, Notes<u32>) = (Notes::default(), Notes::default());
        let (a, looped): (SourceHandle<u32>, SourceHandle<u32>) = (node!(0), node!(0));
        let slow: DerivedHandle<u32> = node!(async |a| {
            let value: u32 = *a.get();
            starts.add(value);
            gate.passed().await;
            if starts.all().len() > 1 {
                looped.set(2);
            }
            value
        });
        let cut_reader: String = format!("writer={}:{}:", file!(), line!() + 1);
        let _reader: DerivedHandle<u32> = node!(|looped| {
            let value: u32 = *looped.get();
            reads.add(value);
            if value > 0 {
                lithia::reflow(slow);
            }
            value
        });
        flushed("its creation").await;
        let cut_before: usize = cuts(&cut_reader);
        looped.set(1);
        flushed("the reflow a write of its input brings").await;
        assert_eq!((starts.all(), reads.all()), (vec![0], vec![0, 1]));
        if superseded {
            a.set(1);
            flushed("the write that supersedes the run").await;
            assert_eq!(starts.all(), [0, 1]);
        }
        gate.open();
        lithia::testing::settled(&slow).await;
        lithia::testing::settled(&looped).await;
        assert!(cuts(&cut_reader) > cut_before, "the reader ran again on its own chain, superseded: {superseded}");
        if !superseded {
            assert_eq!((starts.all(), reads.all()), (vec![0, 0], vec![0, 1, 2]));
        }
    }
}

/// A keyed async source whose block a refresh stops awaits nothing any more: the next block starts before `flush`
/// returns, though the one it replaces had taken over from another. It emits, so its run is in flight while it awaits.
// On one thread, so that the stopped block's task cannot end while a `flush` that need not wait for it returns.
#[lithia::test(tokio::test(flavor = "current_thread"))]
async fn flush_waits_for_the_block_that_replaces_one_that_took_over() {
    let starts: Notes<u32> = Notes::default();
    let version: SourceHandle<u32> = node!(1);
    let _creator: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|version| {
        let number: u32 = *version.get();
        vec![node!(
            async {
                starts.add(*number);
                std::future::pending::<()>().await;
                emit { node: *number };
            },
            { key: 0u8 },
        )]
    });
    flushed("its creation").await;
    for number in 2..=4u32 {
        version.set(number);
        flushed(&format!("{number}")).await;
        assert_eq!(starts.all().last(), Some(&number), "`flush` returned before the block had started");
    }
}

/// How the run ends whose result a successor started too soon for.
#[derive(Clone, Copy, PartialEq)]
enum JoinedRun {
    Changes,
    EqualsTheLast,
    Panics,
}

/// A successor whose predecessor had released all it took over has released only with its own first poll: until then
/// `flush` waits for a change it came too late for, one it read, or a parent's failure (spec §7.2, §11.3).
async fn flush_waits_for_a_run_that_took_over_only_released_propagation_windows(joined_run: JoinedRun) {
    const LONG: Duration = Duration::from_secs(10);
    let [awaited, polled, superseded, framed, started, flush_returned]: [Gate; 6] =
        std::array::from_fn(|_: usize| Gate::shut());
    let (runs, early): (Notes<(u32, u32)>, Notes<()>) = (Notes::default(), Notes::default());
    let (p, q): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(1));
    let _writer: DerivedHandle<()> = node!(|p| {
        if *p.get() == 2 {
            assert!(superseded.blocks_for(LONG));
            q.set(2);
        }
    });
    let joined: DerivedHandle<u32> = node!(|q| {
        let value: u32 = *q.get();
        if value == 2 {
            // The write has framed `h` again, through this node.
            framed.open();
            assert!(started.blocks_for(LONG));
            assert!(*joined_run != JoinedRun::Panics, "panics on purpose");
        }
        if *joined_run == JoinedRun::Changes { value } else { 1 }
    });
    let h: DerivedHandle<u32> = node!(async |p, joined| {
        let read: (u32, u32) = (*p.get(), *joined.get());
        runs.add(read);
        if read.0 == 1 {
            awaited.passed().await;
            // Superseded within this poll, it stops only after its node's entry waits again.
            polled.open();
            assert!(framed.blocks_for(LONG));
            std::future::pending::<()>().await;
        }
        if read == (2, 1) {
            started.open();
            if flush_returned.blocks_for(Duration::from_millis(200)) {
                early.add(());
            }
        }
        read.0 * 10 + read.1
    }, { resilience: NONE });
    flushed("its creation").await;
    awaited.open();
    polled.passed().await;
    p.set(2);
    superseded.open();
    flushed("a write").await;
    flush_returned.open();
    lithia::testing::settled(&h).await;
    assert_eq!(early.all(), [], "`flush` returned while a run on the write was in its first poll");
    if joined_run == JoinedRun::Panics {
        assert_eq!((runs.all(), *h.node.state().get()), (vec![(1, 1), (2, 1)], State::Failed));
        return;
    }
    let last: (u32, u32) = (2, if joined_run == JoinedRun::Changes { 2 } else { 1 });
    assert_eq!((runs.all().last(), *h.get()), (Some(&last), last.0 * 10 + last.1));
    assert_eq!(runs.all().len(), if joined_run == JoinedRun::Changes { 3 } else { 2 });
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn flush_waits_for_a_successor_in_its_first_poll_that_came_too_soon_for_a_change() {
    flush_waits_for_a_run_that_took_over_only_released_propagation_windows(JoinedRun::Changes).await;
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn flush_waits_for_a_successor_in_its_first_poll_that_read_a_change() {
    flush_waits_for_a_run_that_took_over_only_released_propagation_windows(JoinedRun::EqualsTheLast).await;
}

#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn flush_waits_for_a_successor_in_its_first_poll_whose_node_a_parent_fails() {
    flush_waits_for_a_run_that_took_over_only_released_propagation_windows(JoinedRun::Panics).await;
}

/// A node that nothing can change any more, but whose run awaits, runs once more on the input that waits for that run: an
/// emission is its last once no other run of it is due.
#[lithia::test]
async fn a_node_whose_run_awaits_as_its_scoped_parent_goes_ends_on_the_input_that_waits() {
    let gate: Gate = Gate::shut();
    let starts: Notes<u32> = Notes::default();
    let p: SourceHandle<u32> = node!(1);
    let base: usize = lithia::testing::live_nodes().await;
    let price: SourceHandle<u32> = node!(1).scoped();
    node!(async |p, price| {
        starts.add(*p.get() * *price.get());
        gate.passed().await;
    });
    flushed("its creation").await;
    // The run at 2 takes over from the one at 1; 3 waits for it.
    for value in 2..=3u32 {
        p.set(value);
        flushed(&format!("{value}")).await;
    }
    assert_eq!(starts.all(), [1, 2]);
    drop(price);
    assert_eq!(lithia::testing::live_nodes().await, base + 2, "it is at work, and holds what it read");
    gate.open();
    until(|| starts.all() == [1, 2, 3]).await;
    while lithia::testing::live_nodes().await != base {
        tokio::task::yield_now().await;
    }
    p.set(4);
    flushed("a write to what it read").await;
    assert_eq!(starts.all(), [1, 2, 3], "a node that has ended ran");
}
