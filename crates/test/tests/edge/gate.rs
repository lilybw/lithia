// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A gate a test holds a body at, on its thread.

use std::sync::{Arc, Mutex, mpsc};

/// The side of a gate a body holds at: the first to come waits there until the test opens it.
#[derive(Clone)]
pub(crate) struct Hold(Arc<Mutex<Option<mpsc::Receiver<()>>>>);

impl Hold {
    pub(crate) fn hold(&self) {
        let Some(opened) = self.0.lock().unwrap().take() else { return };
        // The task this worker woke last would wait behind it; a newer one lets another worker take that.
        drop(tokio::spawn(async {}));
        let _ = opened.recv();
    }
}

/// The test's side of a gate.
pub(crate) struct Gate(mpsc::Sender<()>);

impl Gate {
    pub(crate) fn open(&self) {
        self.0.send(()).unwrap();
    }
}

pub(crate) fn gate() -> (Hold, Gate) {
    let (opening, opened): (mpsc::Sender<()>, mpsc::Receiver<()>) = mpsc::channel();
    (Hold(Arc::new(Mutex::new(Some(opened)))), Gate(opening))
}
