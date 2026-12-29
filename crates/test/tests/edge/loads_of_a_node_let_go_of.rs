// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The loads of a node nothing reaches any more, which declines a run and owes it to what reaches it again (spec §3.6,
//! §3.7, §7.2, Creator order).

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use lithia::{Changes, DerivedHandle, SourceHandle, State, StateReader, node};
use lithia_test::until;
use tokio::sync::Semaphore;

type Notes = Arc<Mutex<Vec<String>>>;

/// Notes the end of the load it is in.
struct NotesItsEnd(Notes, u32);

impl Drop for NotesItsEnd {
    fn drop(&mut self) {
        self.0.lock().unwrap().push(format!("load {} gone", self.1));
    }
}

/// An output loaded by every run of its host-node, whose loads give the value the run read once the test lets them.
struct LoadedOutput {
    input: SourceHandle<u32>,
    /// Let go of, it leaves the output to its handles.
    price: Option<SourceHandle<u32>>,
    handle: Option<DerivedHandle<u32>>,
    /// Reaches nothing until it is cloned.
    state: StateReader,
    /// Holds the output weakly.
    values: Changes<u32>,
    gate: Arc<Semaphore>,
    notes: Notes,
}

impl LoadedOutput {
    /// Whose loads are made by `loaded`, of the value the run read and the gate.
    fn new<L: Future<Output = u32> + Send + 'static>(
        loaded: impl Fn(u32, Arc<Semaphore>) -> L + Send + Sync + 'static,
    ) -> LoadedOutput {
        let (input, price): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(2).scoped());
        let (gate, notes): (Arc<Semaphore>, Notes) = (Arc::new(Semaphore::new(0)), Notes::default());
        let (opened, noted): (Arc<Semaphore>, Notes) = (gate.clone(), notes.clone());
        let host = node!(|input, price| (a: u32) {
            let value: u32 = *input.get();
            let _ = price.get();
            noted.lock().unwrap().push(format!("run {value}"));
            let (load, end): (L, NotesItsEnd) = (loaded(value, opened.clone()), NotesItsEnd(noted.clone(), value));
            emit { a: async move {
                let _end: NotesItsEnd = end;
                load.await
            } };
        });
        let a: DerivedHandle<u32> = host.a.clone();
        let (state, values): (StateReader, Changes<u32>) = (a.node.state(), a.changes());
        LoadedOutput { input, price: Some(price), handle: Some(a), state, values, gate, notes }
    }

    /// One whose loads wait for the gate.
    fn gated() -> LoadedOutput {
        LoadedOutput::new(async |value: u32, gate: Arc<Semaphore>| {
            gate.acquire().await.unwrap().forget();
            value
        })
    }

    fn let_go(&mut self) {
        drop((self.handle.take(), self.price.take()));
    }

    fn noted(&self) -> Vec<String> {
        self.notes.lock().unwrap().clone()
    }

    /// Lets the load under way give its value, and no later one.
    async fn load_lands(&self) {
        self.gate.add_permits(1);
        until(|| *self.state.get() == State::Ready).await;
        lithia::flush().await;
        assert_eq!(self.gate.available_permits(), 0);
    }
}

/// A node declines a run as the load of its last one is under way: that load goes on and lands, unless the owed run
/// comes first, whose load then takes its place as any later run's does (spec §3.7 rule 5, §7.2, Creator order).
#[lithia::test]
async fn a_load_goes_on_as_its_node_declines_a_run() {
    for (let_go, lands_first, expected) in [
        (false, false, ["run 1", "run 2", "load 1 gone", "load 2 gone"]),
        (true, false, ["run 1", "run 2", "load 1 gone", "load 2 gone"]),
        (true, true, ["run 1", "load 1 gone", "run 2", "load 2 gone"]),
    ] {
        let mut output: LoadedOutput = LoadedOutput::gated();
        lithia::flush().await;
        if let_go {
            output.let_go();
        }
        output.input.set(2);
        lithia::flush().await;
        if let_go {
            assert_eq!((*output.state.get(), output.noted()), (State::Pending, vec!["run 1".to_owned()]));
        }
        if lands_first {
            output.load_lands().await;
            assert_eq!(*output.values.next().await.unwrap(), 1);
        }
        let _kept: StateReader = output.state.clone();
        lithia::flush().await;
        assert_eq!(*output.state.get(), State::Pending, "the later run's load is awaited");
        until(|| output.noted().contains(&"load 1 gone".to_owned())).await; // its task drops it
        output.load_lands().await;
        assert_eq!(*output.values.next().await.unwrap(), 2);
        assert_eq!(output.noted(), expected, "let go {let_go}, lands first {lands_first}");
    }
}

/// A load's own code reaches its node, whose run it was that the node had declined: what the load does is a batch of
/// its own, which takes that run along (spec §7.1 rule 3, §7.2, Creator order).
#[lithia::test]
async fn a_load_whose_code_reaches_its_node_starts_the_run_it_owes() {
    let (input, price): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(2).scoped());
    let runs: Arc<Mutex<Vec<u32>>> = Arc::default();
    let noted: Arc<Mutex<Vec<u32>>> = runs.clone();
    let double: DerivedHandle<u32> = node!(|input, price| {
        noted.lock().unwrap().push(*input.get());
        *input.get() * *price.get()
    });
    lithia::flush().await;
    let state: StateReader = double.node.state();
    let mut values: Changes<u32> = double.changes();
    drop((double, price));
    input.set(3);
    lithia::flush().await;
    assert_eq!(*runs.lock().unwrap(), [1], "nothing reaches the node");

    let kept: Arc<Mutex<Option<StateReader>>> = Arc::default();
    let (keeps, loading): (Arc<Mutex<Option<StateReader>>>, SourceHandle<u32>) = (kept.clone(), node!(0));
    loading.load(async move {
        *keeps.lock().unwrap() = Some(state.clone());
        1
    });
    assert_eq!(*loading.changes().next().await.unwrap(), 1);
    lithia::flush().await;
    assert_eq!(*runs.lock().unwrap(), [1, 3]);
    assert_eq!(*values.next().await.unwrap(), 6);
}

/// A node let go of, written and reached again while its load is in its first poll: the write waits for no first poll
/// as its run is declined, and the owed run comes once, whose load takes the place of the one polled (spec §3.7 rule 5,
/// §7.2, Creator order).
#[lithia::test(tokio::test(flavor = "multi_thread", worker_threads = 4))]
async fn a_node_reached_again_during_its_loads_first_poll_runs_once_more() {
    let (polled, is_polled): (Sender<()>, Receiver<()>) = channel();
    let (lets_on, let_on): (Sender<()>, Receiver<()>) = channel();
    let first: Mutex<Option<(Sender<()>, Receiver<()>)>> = Mutex::new(Some((polled, let_on)));
    let mut output: LoadedOutput = LoadedOutput::new(move |value: u32, _: Arc<Semaphore>| {
        let first: Option<(Sender<()>, Receiver<()>)> = first.lock().unwrap().take();
        async move {
            if let Some((polled, let_on)) = first {
                polled.send(()).unwrap();
                let_on.recv().unwrap();
            }
            value
        }
    });
    tokio::task::yield_now().await; // delivers its creation
    is_polled.recv().unwrap();
    output.let_go();
    // In a scope of its own: this one's stays open during the first poll.
    let written: SourceHandle<u32> = output.input.clone();
    let writes = async move {
        written.set(2);
        lithia::flush().await;
    };
    tokio::spawn(writes).await.unwrap();
    assert_eq!((*output.state.get(), output.noted()), (State::Pending, vec!["run 1".to_owned()]));

    let kept: StateReader = output.state.clone();
    until(|| output.noted().contains(&"run 2".to_owned())).await;
    lets_on.send(()).unwrap();
    lithia::flush().await;
    until(|| *kept.get() == State::Ready).await;
    assert_eq!(*output.values.next().await.unwrap(), 2);
    until(|| output.noted().len() == 4).await;
    let mut noted: Vec<String> = output.noted();
    noted.sort();
    assert_eq!(noted, ["load 1 gone", "load 2 gone", "run 1", "run 2"]);
}

/// A node that owes a run has none behind its value, as one whose load a parent's failure dropped has: once its parent
/// has failed and recovered, on the very value the first run read, it runs once (spec §7.2, Creator order; §9.2).
#[lithia::test]
async fn a_node_that_owes_a_run_as_its_parent_fails_runs_once_it_recovers() {
    for reached_while_failed in [true, false] {
        let (input, price): (SourceHandle<u32>, SourceHandle<u32>) = (node!(1), node!(2).scoped());
        let rates: DerivedHandle<u32> = node!(|input| {
            assert!(*input.get() != 3, "panics on purpose");
            *input.get()
        });
        let runs: Arc<Mutex<Vec<u32>>> = Arc::default();
        let noted: Arc<Mutex<Vec<u32>>> = runs.clone();
        let host = node!(|rates, price| (a: u32 { resilience: NONE }) {
            let value: u32 = *rates.get() * *price.get();
            noted.lock().unwrap().push(value);
            emit { a: async move { value } };
        }, { resilience: NONE });
        let a: DerivedHandle<u32> = host.a.clone();
        let state: StateReader = a.node.state();
        lithia::flush().await;
        drop((host, a, price));
        for value in [2, 3] {
            input.set(value);
            lithia::flush().await;
        }
        assert_eq!((*state.get(), runs.lock().unwrap().clone()), (State::Failed, vec![2]));
        let kept: Option<StateReader> = reached_while_failed.then(|| state.clone());
        lithia::flush().await;
        assert_eq!((*state.get(), runs.lock().unwrap().clone()), (State::Failed, vec![2]));
        input.set(1);
        lithia::flush().await;
        let kept: StateReader = kept.unwrap_or_else(|| {
            assert_eq!(*runs.lock().unwrap(), [2], "nothing reaches the node");
            state.clone()
        });
        lithia::flush().await;
        assert_eq!((*kept.get(), runs.lock().unwrap().clone()), (State::Ready, vec![2, 2]));
    }
}
