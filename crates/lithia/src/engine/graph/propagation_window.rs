// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The propagation window tree and its progress accounting (spec §7.1, §11.4 step 6).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::engine::sync::{AtomicUsize, Mutex, MutexGuard};
use tokio::sync::Notify;
use tokio::sync::futures::Notified;

use crate::engine::graph::ids::{NodeId, PropagationWindowId, WriterId, next_propagation_window_id};
use crate::engine::graph::scope::Scope;

/// A function waiting for a propagation window to settle.
pub(crate) type SettleHook = Box<dyn FnOnce() + Send>;
/// Propagation window tokens a caller holds, counted by window, closed with [`Tokens::close`] once it holds no
/// node reference (spec §10.1); dropping them unclosed is a bug, caught in debug builds.
#[must_use = "propagation window tokens must be closed with `Tokens::close`"]
#[derive(Default)]
pub(crate) struct PropagationWindowTokens(held::Held);

/// Tokens by propagation window; most steps hold one or two windows' worth, inline.
type TokenList = smallvec::SmallVec<TokenSlots>;
/// The inline part of a `TokenList`.
type TokenSlots = [(Arc<PropagationWindow>, u32); 2];

mod held {
    use std::mem::ManuallyDrop;

    use super::{Arc, PropagationWindow, TokenList};

    /// How many of a list's last entries an appended entry may join; a bounded scan per entry.
    const MERGE_WINDOW: usize = 4;

    /// A `TokenList` that `PropagationWindowTokens` drops by hand, so an empty one costs a test. It is taken,
    /// swapped, read and added to, never assigned over, which would leak the list it held.
    pub(super) struct Held(ManuallyDrop<TokenList>);

    impl Held {
        pub(super) const fn new() -> Held {
            Held(ManuallyDrop::new(TokenList::new_const()))
        }

        /// Takes the list, leaving an empty inline one, which owns nothing.
        pub(super) fn take(&mut self) -> TokenList {
            std::mem::take(&mut *self.0)
        }

        pub(super) fn swap(&mut self, other: &mut Held) {
            std::mem::swap(&mut self.0, &mut other.0);
        }

        pub(super) fn list(&self) -> &TokenList {
            &self.0
        }

        /// Whether the list is empty and inline, so that leaving it undropped frees nothing.
        pub(super) fn owns_nothing(&self) -> bool {
            self.0.is_empty() && !self.0.spilled()
        }

        /// Adds `count` tokens of `window`, to the last entry if it is `window`'s.
        pub(super) fn add(&mut self, window: Arc<PropagationWindow>, count: u32) {
            match self.0.last_mut() {
                Some((last, held)) if Arc::ptr_eq(last, &window) => *held += count,
                _ => self.0.push((window, count)),
            }
        }

        /// Moves every entry of `other` to this list, adding each to an entry of its propagation window among the
        /// last few here, so a step's list holds an entry per propagation window and stays inline (spec §11.4 step 6).
        pub(super) fn append(&mut self, other: &mut Held) {
            for (window, count) in other.0.drain(..) {
                let recent: usize = self.0.len().saturating_sub(MERGE_WINDOW);
                match self.0[recent..]
                    .iter_mut()
                    .rev()
                    .find(|(held, _): &&mut (Arc<PropagationWindow>, u32)| Arc::ptr_eq(held, &window))
                {
                    // The entry's own reference outlives the one dropped here.
                    Some((_, held)) => *held += count,
                    None => self.0.push((window, count)),
                }
            }
        }
    }

    impl Default for Held {
        fn default() -> Held {
            Held::new()
        }
    }
}

impl PropagationWindowTokens {
    pub(crate) const fn new() -> PropagationWindowTokens {
        PropagationWindowTokens(held::Held::new())
    }

    /// Adds one token of `window`.
    pub(crate) fn push(&mut self, window: Arc<PropagationWindow>) {
        self.add(window, 1);
    }

    /// Adds `count` tokens of `window`; consecutive tokens of one propagation window share an entry.
    pub(crate) fn add(&mut self, window: Arc<PropagationWindow>, count: u32) {
        if count == 0 {
            return;
        }
        self.0.add(window, count);
    }

    /// Takes over `other`'s tokens.
    pub(crate) fn append(&mut self, mut other: PropagationWindowTokens) {
        if other.is_empty() {
            return;
        }
        if self.is_empty() {
            self.0.swap(&mut other.0);
        } else {
            self.0.append(&mut other.0);
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.list().is_empty()
    }

    /// Whether these are no tokens and hold no buffer, so that forgetting them frees nothing.
    pub(crate) fn owns_nothing(&self) -> bool {
        self.0.owns_nothing()
    }

    /// The propagation windows these tokens are held in, to wait on once they are closed.
    pub(crate) fn windows(&self) -> PropagationWindows {
        self.0.list().iter().map(|(window, _): &(Arc<PropagationWindow>, u32)| window.clone()).collect()
    }

    /// Closes every token; the tokens of one propagation window close in one step, so fewer writes hit its
    /// shared counters, in id order, so loom models stay deterministic.
    pub(crate) fn close(mut self) {
        close_list(self.0.take());
    }
}

/// Closes the tokens of `list`, as `Tokens::close` does.
fn close_list(mut list: TokenList) {
    if list.is_empty() {
        return;
    }
    list.sort_by_key(|(window, _): &(Arc<PropagationWindow>, u32)| window.id);
    let mut list: std::iter::Peekable<smallvec::IntoIter<TokenSlots>> = list.into_iter().peekable();
    while let Some((window, mut count)) = list.next() {
        while let Some((_, more)) = list.next_if(|(next, _): &(Arc<PropagationWindow>, u32)| Arc::ptr_eq(next, &window))
        {
            count += more;
        }
        window.close_tokens(count as usize);
    }
    crate::testing::progress::bump();
}

impl Drop for PropagationWindowTokens {
    fn drop(&mut self) {
        // Most lists are empty and inline, and so own nothing: they are left as they are.
        if self.owns_nothing() {
            return;
        }
        let list: TokenList = self.0.take();
        if !list.is_empty() && !std::thread::panicking() {
            debug_assert!(false, "lithia: propagation window tokens dropped unclosed");
            // A release build closes them late rather than leave the scope unsettled for good.
            close_list(list);
        }
    }
}

/// Propagation windows referred to without holding a token.
pub(crate) type PropagationWindows = Vec<Arc<PropagationWindow>>;

struct Hooks {
    settled: bool,
    list: Vec<SettleHook>,
}

/// One propagation: an outside batch, or one later delivery of a run for one propagation window it serves.
pub(crate) struct PropagationWindow {
    pub(crate) id: PropagationWindowId,
    parent: Option<Arc<PropagationWindow>>,
    pub(crate) scope: Arc<Scope>,
    /// Open entries of this propagation window, including those runs hold.
    open_entries: AtomicUsize,
    /// `open_entries`, plus child windows whose subtree has open work.
    open_subtrees: AtomicUsize,
    notify: Notify,
    hooks: Mutex<Hooks>,
    /// Writes runs delivered into this propagation window, as (writer, written node), for cut reruns (spec §7.4).
    writes: Mutex<Vec<(WriterId, NodeId)>>,
}

impl PropagationWindow {
    /// Opens a root window of `scope`, holding one guard token for the delivery.
    pub(crate) fn root(scope: &Arc<Scope>) -> Arc<PropagationWindow> {
        scope.open_work();
        Self::with(None, scope.clone())
    }

    /// Opens a child window of `parent`, holding one guard token for the delivery.
    pub(crate) fn child(parent: &Arc<PropagationWindow>) -> Arc<PropagationWindow> {
        parent.sub_inc();
        Self::with(Some(parent.clone()), parent.scope.clone())
    }

    fn with(parent: Option<Arc<PropagationWindow>>, scope: Arc<Scope>) -> Arc<PropagationWindow> {
        Arc::new(PropagationWindow {
            id: next_propagation_window_id(),
            parent,
            scope,
            open_entries: AtomicUsize::new(1),
            open_subtrees: AtomicUsize::new(1),
            notify: Notify::new(),
            hooks: Mutex::new(Hooks { settled: false, list: Vec::new() }),
            writes: Mutex::new(Vec::new()),
        })
    }

    /// Records that `writer`'s run wrote `written` in this propagation window.
    pub(crate) fn log_write(&self, writer: WriterId, written: NodeId) {
        let mut guard: MutexGuard<'_, Vec<(WriterId, NodeId)>> = self.writes.lock();
        if !guard.contains(&(writer, written)) {
            guard.push((writer, written));
        }
    }

    /// The nodes `writer` wrote in this propagation window and the windows it descends from.
    pub(crate) fn written_by(&self, writer: WriterId) -> Vec<NodeId> {
        let mut out: Vec<NodeId> = Vec::new();
        let mut at: Option<&PropagationWindow> = Some(self);
        while let Some(window) = at {
            for (by, written) in window.writes.lock().iter() {
                if *by == writer && !out.contains(written) {
                    out.push(*written);
                }
            }
            at = window.parent.as_deref();
        }
        out
    }

    /// Counts one more open entry.
    pub(crate) fn open_token(&self) {
        self.open_entries.fetch_add(1, Ordering::SeqCst);
        self.sub_inc();
    }

    /// Counts one more open entry unless the propagation window has settled; true if it did.
    pub(crate) fn try_open_token(&self) -> bool {
        let mut seen: usize = self.open_entries.load(Ordering::SeqCst);
        loop {
            if seen == 0 {
                return false;
            }
            match self.open_entries.compare_exchange(seen, seen + 1, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => break,
                Err(now) => seen = now,
            }
        }
        self.sub_inc();
        true
    }

    /// Whether every open entry has closed; a settled propagation window never opens one again.
    pub(crate) fn has_settled(&self) -> bool {
        self.open_entries.load(Ordering::SeqCst) == 0
    }

    /// Closes one open entry; the last one settles the propagation window.
    pub(crate) fn close_token(&self) {
        self.close_tokens(1);
    }

    /// Closes `count` open entries at once, as `count` closes in a row would.
    pub(crate) fn close_tokens(&self, count: usize) {
        let before: usize = self.open_entries.fetch_sub(count, Ordering::SeqCst);
        debug_assert!(before >= count, "lithia: propagation window {} closed {count} of its {before} tokens", self.id);
        if before == count {
            self.run_settle_hooks();
        }
        self.sub_dec_by(count);
    }

    fn sub_inc(&self) {
        if self.open_subtrees.fetch_add(1, Ordering::SeqCst) == 0 {
            match &self.parent {
                Some(parent) => parent.sub_inc(),
                None => self.scope.open_work(),
            }
        }
    }

    fn sub_dec(&self) {
        self.sub_dec_by(1);
    }

    fn sub_dec_by(&self, count: usize) {
        let before: usize = self.open_subtrees.fetch_sub(count, Ordering::SeqCst);
        debug_assert!(
            before >= count,
            "lithia: propagation window {} closed {count} of its {before} open subtrees",
            self.id
        );
        if before == count {
            self.notify.notify_waiters();
            match &self.parent {
                Some(parent) => parent.sub_dec(),
                None => self.scope.close_work(),
            }
        }
    }

    fn run_settle_hooks(&self) {
        let hooks: Vec<SettleHook> = {
            let mut guard: MutexGuard<'_, Hooks> = self.hooks.lock();
            guard.settled = true;
            std::mem::take(&mut guard.list)
        };
        for hook in hooks {
            hook();
        }
    }

    /// Runs `hook` once this propagation window's own entries have all closed, or at once if they have.
    pub(crate) fn add_settle_hook(&self, hook: SettleHook) {
        let run_now: Option<SettleHook> = {
            let mut guard: MutexGuard<'_, Hooks> = self.hooks.lock();
            if guard.settled && self.open_entries.load(Ordering::SeqCst) == 0 {
                Some(hook)
            } else {
                guard.list.push(hook);
                None
            }
        };
        if let Some(hook) = run_now {
            hook();
        }
    }

    /// Waits until this propagation window and every child window have no open work.
    pub(crate) async fn wait_subtree(&self) {
        loop {
            let notified: Notified<'_> = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.open_subtrees.load(Ordering::SeqCst) == 0 {
                return;
            }
            notified.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::graph::ids::next_node_id;

    /// A root window with `open` tokens opened beyond its guard.
    fn window(open: u32) -> Arc<PropagationWindow> {
        let window: Arc<PropagationWindow> = PropagationWindow::root(&Scope::new());
        for _ in 0..open {
            window.open_token();
        }
        window
    }

    /// Asserts that `windows` are referred to only by the caller and hold only their guard token.
    fn returned(windows: &[Arc<PropagationWindow>]) {
        for window in windows {
            assert_eq!(Arc::strong_count(window), 1, "propagation window {} still referred to", window.id);
            assert_eq!(
                window.open_entries.load(Ordering::SeqCst),
                1,
                "propagation window {} has tokens open",
                window.id
            );
        }
    }

    #[test]
    fn a_writer_wrote_the_nodes_of_its_propagation_window_and_the_propagation_windows_it_descends_from_once_each() {
        let parent: Arc<PropagationWindow> = window(0);
        let child: Arc<PropagationWindow> = PropagationWindow::child(&parent);
        let (a, b): (WriterId, WriterId) = (WriterId::lineage(1), WriterId::lineage(2));
        let (n1, n2, n3): (NodeId, NodeId, NodeId) = (next_node_id(), next_node_id(), next_node_id());
        parent.log_write(a, n1);
        parent.log_write(b, n2);
        child.log_write(a, n1);
        child.log_write(a, n1);
        child.log_write(a, n3);
        child.log_write(b, n3);
        assert_eq!(child.written_by(a), vec![n1, n3]);
        assert_eq!(child.written_by(b), vec![n3, n2]);
        assert_eq!(parent.written_by(a), vec![n1]);
        assert!(child.written_by(WriterId::lineage(3)).is_empty());
    }

    #[test]
    fn a_settled_propagation_window_opens_no_token() {
        let window: Arc<PropagationWindow> = window(0);
        assert!(window.try_open_token() && !window.has_settled());
        assert_eq!(window.open_entries.load(Ordering::SeqCst), 2);
        window.close_token();
        window.close_token();
        assert!(window.has_settled());
        assert!(!window.try_open_token());
        assert_eq!(window.open_entries.load(Ordering::SeqCst), 0, "a refused token is not counted");
    }

    #[test]
    fn a_settle_hook_runs_once_its_propagation_window_has_no_open_entry_and_at_once_after() {
        let ran: Arc<AtomicUsize> = Arc::default();
        let hook = |ran: &Arc<AtomicUsize>| -> SettleHook {
            let ran: Arc<AtomicUsize> = ran.clone();
            Box::new(move || {
                ran.fetch_add(1, Ordering::SeqCst);
            })
        };
        let window: Arc<PropagationWindow> = window(1);
        window.add_settle_hook(hook(&ran));
        window.close_token();
        assert_eq!(ran.load(Ordering::SeqCst), 0, "an entry is open");
        window.close_token();
        assert_eq!(ran.load(Ordering::SeqCst), 1);
        window.add_settle_hook(hook(&ran));
        assert_eq!(ran.load(Ordering::SeqCst), 2, "settled already");
        // An entry opened again past a settling (by hand: a settled propagation window takes none) holds the hook back.
        window.open_token();
        window.add_settle_hook(hook(&ran));
        assert_eq!(ran.load(Ordering::SeqCst), 2);
        window.close_token();
        assert_eq!(ran.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn inline_and_spilled_tokens_close_every_count() {
        let windows: Vec<Arc<PropagationWindow>> = (0..4).map(|_: usize| window(3)).collect();
        let mut inline: PropagationWindowTokens = PropagationWindowTokens::new();
        inline.push(windows[0].clone());
        inline.add(windows[0].clone(), 2);
        inline.add(windows[1].clone(), 0);
        assert!(!inline.owns_nothing() && inline.0.list().len() == 1);
        let mut spilled: PropagationWindowTokens = PropagationWindowTokens::new();
        for window in &windows[1..] {
            spilled.add(window.clone(), 3);
        }
        assert!(spilled.0.list().spilled());
        inline.close();
        spilled.close();
        returned(&windows);
    }

    #[test]
    fn appended_tokens_close_every_count() {
        let windows: Vec<Arc<PropagationWindow>> = (0..6).map(|_: usize| window(1)).collect();
        // Into an empty list, which takes the other's over; then from an empty one.
        let mut tokens: PropagationWindowTokens = PropagationWindowTokens::new();
        let mut inline: PropagationWindowTokens = PropagationWindowTokens::new();
        inline.push(windows[0].clone());
        tokens.append(inline);
        tokens.append(PropagationWindowTokens::new());
        // A spilled list into one that holds tokens, and inline into spilled, then spilled into empty.
        let mut spilled: PropagationWindowTokens = PropagationWindowTokens::new();
        for window in &windows[1..4] {
            spilled.push(window.clone());
        }
        tokens.append(spilled);
        assert!(tokens.0.list().spilled() && tokens.0.list().len() == 4);
        let mut more: PropagationWindowTokens = PropagationWindowTokens::new();
        more.push(windows[4].clone());
        tokens.append(more);
        let mut last: PropagationWindowTokens = PropagationWindowTokens::new();
        last.append(tokens);
        last.push(windows[5].clone());
        assert_eq!(last.windows().len(), 6);
        last.close();
        returned(&windows);
    }

    #[test]
    fn appended_tokens_of_one_propagation_window_share_an_entry() {
        let windows: Vec<Arc<PropagationWindow>> = (0..2).map(|_: usize| window(50)).collect();
        let mut tokens: PropagationWindowTokens = PropagationWindowTokens::new();
        for round in 0..100 {
            let mut run: PropagationWindowTokens = PropagationWindowTokens::new();
            run.push(windows[round % 2].clone());
            tokens.append(run);
        }
        assert!(tokens.0.list().len() == 2 && !tokens.0.list().spilled(), "an entry per propagation window, inline");
        assert_eq!(tokens.0.list().iter().map(|(_, count): &(Arc<PropagationWindow>, u32)| *count).sum::<u32>(), 100);
        tokens.close();
        returned(&windows);
    }

    #[test]
    fn dropped_tokens_return_every_reference() {
        let windows: Vec<Arc<PropagationWindow>> = (0..3).map(|_: usize| window(1)).collect();
        windows[0].open_token();
        drop(PropagationWindowTokens::new());
        // Spilled, then emptied: its buffer is freed, though it holds no token.
        let mut spilled: PropagationWindowTokens = PropagationWindowTokens::new();
        for window in &windows {
            spilled.push(window.clone());
        }
        let mut holder: PropagationWindowTokens = PropagationWindowTokens::new();
        holder.push(windows[0].clone());
        let mut emptied: PropagationWindowTokens = PropagationWindowTokens::new();
        emptied.0.swap(&mut spilled.0);
        holder.0.append(&mut emptied.0);
        assert!(emptied.0.list().is_empty() && emptied.0.list().spilled() && !emptied.owns_nothing());
        drop(emptied);
        drop(spilled);
        // Dropped unclosed: a debug build reports it and lets go of the propagation windows, a release build closes
        // them.
        let dropped: std::thread::Result<()> =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || drop(holder)));
        assert_eq!(dropped.is_err(), cfg!(debug_assertions));
        for window in &windows {
            assert_eq!(Arc::strong_count(window), 1, "propagation window {} still referred to", window.id);
        }
        if cfg!(debug_assertions) {
            // The four tokens the dropped list held were never closed.
            assert_eq!(
                windows
                    .iter()
                    .map(|window: &Arc<PropagationWindow>| window.open_entries.load(Ordering::SeqCst))
                    .sum::<usize>(),
                3 + 4
            );
        } else {
            returned(&windows);
        }
    }
}
