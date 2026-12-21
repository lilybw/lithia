// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The epoch tree and its progress accounting (spec §7.1, §11.4 step 6).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::engine::sync::{AtomicUsize, Mutex, MutexGuard};
use tokio::sync::Notify;
use tokio::sync::futures::Notified;

use crate::engine::graph::ids::{EpochId, NodeId, WriterId, next_epoch_id};
use crate::engine::graph::scope::Scope;

/// A function waiting for an epoch to settle.
pub(crate) type SettleHook = Box<dyn FnOnce() + Send>;
/// Epoch tokens a caller holds, counted by epoch, closed with [`Tokens::close`] once it holds no
/// node reference (spec §10.1); dropping them unclosed is a bug, caught in debug builds.
#[must_use = "epoch tokens must be closed with `Tokens::close`"]
#[derive(Default)]
pub(crate) struct Tokens(held::Held);

/// Tokens by epoch; most steps hold one or two epochs' worth, inline.
type TokenList = smallvec::SmallVec<TokenSlots>;
/// The inline part of a `TokenList`.
type TokenSlots = [(Arc<Epoch>, u32); 2];

mod held {
    use std::mem::ManuallyDrop;

    use super::{Arc, Epoch, TokenList};

    /// How many of a list's last entries an appended entry may join; a bounded scan per entry.
    const MERGE_WINDOW: usize = 4;

    /// A `TokenList` that `Tokens` drops by hand, so an empty one costs a test. It is taken,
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

        /// Adds `count` tokens of `epoch`, to the last entry if it is `epoch`'s.
        pub(super) fn add(&mut self, epoch: Arc<Epoch>, count: u32) {
            match self.0.last_mut() {
                Some((last, held)) if Arc::ptr_eq(last, &epoch) => *held += count,
                _ => self.0.push((epoch, count)),
            }
        }

        /// Moves every entry of `other` to this list, adding each to an entry of its epoch among the
        /// last few here, so a step's list holds an entry per epoch and stays inline (spec §11.4 step 6).
        pub(super) fn append(&mut self, other: &mut Held) {
            for (epoch, count) in other.0.drain(..) {
                let recent: usize = self.0.len().saturating_sub(MERGE_WINDOW);
                match self.0[recent..]
                    .iter_mut()
                    .rev()
                    .find(|(held, _): &&mut (Arc<Epoch>, u32)| Arc::ptr_eq(held, &epoch))
                {
                    // The entry's own reference outlives the one dropped here.
                    Some((_, held)) => *held += count,
                    None => self.0.push((epoch, count)),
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

impl Tokens {
    pub(crate) const fn new() -> Tokens {
        Tokens(held::Held::new())
    }

    /// Adds one token of `epoch`.
    pub(crate) fn push(&mut self, epoch: Arc<Epoch>) {
        self.add(epoch, 1);
    }

    /// Adds `count` tokens of `epoch`; consecutive tokens of one epoch share an entry.
    pub(crate) fn add(&mut self, epoch: Arc<Epoch>, count: u32) {
        if count == 0 {
            return;
        }
        self.0.add(epoch, count);
    }

    /// Takes over `other`'s tokens.
    pub(crate) fn append(&mut self, mut other: Tokens) {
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

    /// The epochs these tokens are held in, to wait on once they are closed.
    pub(crate) fn epochs(&self) -> Epochs {
        self.0.list().iter().map(|(epoch, _): &(Arc<Epoch>, u32)| epoch.clone()).collect()
    }

    /// Closes every token; the tokens of one epoch close in one step, so fewer writes hit its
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
    list.sort_by_key(|(epoch, _): &(Arc<Epoch>, u32)| epoch.id);
    let mut list: std::iter::Peekable<smallvec::IntoIter<TokenSlots>> = list.into_iter().peekable();
    while let Some((epoch, mut count)) = list.next() {
        while let Some((_, more)) = list.next_if(|(next, _): &(Arc<Epoch>, u32)| Arc::ptr_eq(next, &epoch)) {
            count += more;
        }
        epoch.close_tokens(count as usize);
    }
    crate::testing::progress::bump();
}

impl Drop for Tokens {
    fn drop(&mut self) {
        // Most lists are empty and inline, and so own nothing: they are left as they are.
        if self.owns_nothing() {
            return;
        }
        let list: TokenList = self.0.take();
        if !list.is_empty() && !std::thread::panicking() {
            debug_assert!(false, "lithia: epoch tokens dropped unclosed");
            // A release build closes them late rather than leave the scope unsettled for good.
            close_list(list);
        }
    }
}

/// Epochs referred to without holding a token.
pub(crate) type Epochs = Vec<Arc<Epoch>>;

struct Hooks {
    settled: bool,
    list: Vec<SettleHook>,
}

/// One propagation: an outside batch, or one later delivery of a run for one epoch it serves.
pub(crate) struct Epoch {
    pub(crate) id: EpochId,
    parent: Option<Arc<Epoch>>,
    pub(crate) scope: Arc<Scope>,
    /// Open entries of this epoch, including those runs hold.
    own: AtomicUsize,
    /// `own`, plus child epochs whose subtree has open work.
    sub: AtomicUsize,
    notify: Notify,
    hooks: Mutex<Hooks>,
    /// Writes runs delivered into this epoch, as (writer, written node), for cut reruns (spec §7.4).
    writes: Mutex<Vec<(WriterId, NodeId)>>,
}

impl Epoch {
    /// Opens a root epoch of `scope`, holding one guard token for the delivery.
    pub(crate) fn root(scope: &Arc<Scope>) -> Arc<Epoch> {
        scope.inc();
        Self::with(None, scope.clone())
    }

    /// Opens a child epoch of `parent`, holding one guard token for the delivery.
    pub(crate) fn child(parent: &Arc<Epoch>) -> Arc<Epoch> {
        parent.sub_inc();
        Self::with(Some(parent.clone()), parent.scope.clone())
    }

    fn with(parent: Option<Arc<Epoch>>, scope: Arc<Scope>) -> Arc<Epoch> {
        Arc::new(Epoch {
            id: next_epoch_id(),
            parent,
            scope,
            own: AtomicUsize::new(1),
            sub: AtomicUsize::new(1),
            notify: Notify::new(),
            hooks: Mutex::new(Hooks { settled: false, list: Vec::new() }),
            writes: Mutex::new(Vec::new()),
        })
    }

    /// Records that `writer`'s run wrote `written` in this epoch.
    pub(crate) fn log_write(&self, writer: WriterId, written: NodeId) {
        let mut guard: MutexGuard<'_, Vec<(WriterId, NodeId)>> = self.writes.lock();
        if !guard.contains(&(writer, written)) {
            guard.push((writer, written));
        }
    }

    /// The nodes `writer` wrote in this epoch and the epochs it descends from.
    pub(crate) fn written_by(&self, writer: WriterId) -> Vec<NodeId> {
        let mut out: Vec<NodeId> = Vec::new();
        let mut at: Option<&Epoch> = Some(self);
        while let Some(epoch) = at {
            for (by, written) in epoch.writes.lock().iter() {
                if *by == writer && !out.contains(written) {
                    out.push(*written);
                }
            }
            at = epoch.parent.as_deref();
        }
        out
    }

    /// Counts one more open entry.
    pub(crate) fn open_token(&self) {
        self.own.fetch_add(1, Ordering::SeqCst);
        self.sub_inc();
    }

    /// Counts one more open entry unless the epoch has settled; true if it did.
    pub(crate) fn try_open_token(&self) -> bool {
        let mut seen: usize = self.own.load(Ordering::SeqCst);
        loop {
            if seen == 0 {
                return false;
            }
            match self.own.compare_exchange(seen, seen + 1, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => break,
                Err(now) => seen = now,
            }
        }
        self.sub_inc();
        true
    }

    /// Whether every open entry has closed; a settled epoch never opens one again.
    pub(crate) fn has_settled(&self) -> bool {
        self.own.load(Ordering::SeqCst) == 0
    }

    /// Closes one open entry; the last one settles the epoch.
    pub(crate) fn close_token(&self) {
        self.close_tokens(1);
    }

    /// Closes `count` open entries at once, as `count` closes in a row would.
    pub(crate) fn close_tokens(&self, count: usize) {
        let before: usize = self.own.fetch_sub(count, Ordering::SeqCst);
        debug_assert!(before >= count, "lithia: epoch {} closed {count} of its {before} tokens", self.id);
        if before == count {
            self.on_settled();
        }
        self.sub_dec_by(count);
    }

    fn sub_inc(&self) {
        if self.sub.fetch_add(1, Ordering::SeqCst) == 0 {
            match &self.parent {
                Some(parent) => parent.sub_inc(),
                None => self.scope.inc(),
            }
        }
    }

    fn sub_dec(&self) {
        self.sub_dec_by(1);
    }

    fn sub_dec_by(&self, count: usize) {
        let before: usize = self.sub.fetch_sub(count, Ordering::SeqCst);
        debug_assert!(before >= count, "lithia: epoch {} closed {count} of its {before} open subtrees", self.id);
        if before == count {
            self.notify.notify_waiters();
            match &self.parent {
                Some(parent) => parent.sub_dec(),
                None => self.scope.dec(),
            }
        }
    }

    fn on_settled(&self) {
        let hooks: Vec<SettleHook> = {
            let mut guard: MutexGuard<'_, Hooks> = self.hooks.lock();
            guard.settled = true;
            std::mem::take(&mut guard.list)
        };
        for hook in hooks {
            hook();
        }
    }

    /// Runs `hook` once this epoch's own entries have all closed, or at once if they have.
    pub(crate) fn on_settle(&self, hook: SettleHook) {
        let run_now: Option<SettleHook> = {
            let mut guard: MutexGuard<'_, Hooks> = self.hooks.lock();
            if guard.settled && self.own.load(Ordering::SeqCst) == 0 {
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

    /// Waits until this epoch and every child epoch have no open work.
    pub(crate) async fn wait_subtree(&self) {
        loop {
            let notified: Notified<'_> = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.sub.load(Ordering::SeqCst) == 0 {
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

    /// A root epoch with `open` tokens opened beyond its guard.
    fn epoch(open: u32) -> Arc<Epoch> {
        let epoch: Arc<Epoch> = Epoch::root(&Scope::new());
        for _ in 0..open {
            epoch.open_token();
        }
        epoch
    }

    /// Asserts that `epochs` are referred to only by the caller and hold only their guard token.
    fn returned(epochs: &[Arc<Epoch>]) {
        for epoch in epochs {
            assert_eq!(Arc::strong_count(epoch), 1, "epoch {} still referred to", epoch.id);
            assert_eq!(epoch.own.load(Ordering::SeqCst), 1, "epoch {} has tokens open", epoch.id);
        }
    }

    #[test]
    fn a_writer_wrote_the_nodes_of_its_epoch_and_the_epochs_it_descends_from_once_each() {
        let parent: Arc<Epoch> = epoch(0);
        let child: Arc<Epoch> = Epoch::child(&parent);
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
    fn a_settled_epoch_opens_no_token() {
        let epoch: Arc<Epoch> = epoch(0);
        assert!(epoch.try_open_token() && !epoch.has_settled());
        assert_eq!(epoch.own.load(Ordering::SeqCst), 2);
        epoch.close_token();
        epoch.close_token();
        assert!(epoch.has_settled());
        assert!(!epoch.try_open_token());
        assert_eq!(epoch.own.load(Ordering::SeqCst), 0, "a refused token is not counted");
    }

    #[test]
    fn a_settle_hook_runs_once_its_epoch_has_no_open_entry_and_at_once_after() {
        let ran: Arc<std::sync::atomic::AtomicUsize> = Arc::default();
        let hook = |ran: &Arc<std::sync::atomic::AtomicUsize>| -> SettleHook {
            let ran: Arc<std::sync::atomic::AtomicUsize> = ran.clone();
            Box::new(move || {
                ran.fetch_add(1, Ordering::SeqCst);
            })
        };
        let epoch: Arc<Epoch> = epoch(1);
        epoch.on_settle(hook(&ran));
        epoch.close_token();
        assert_eq!(ran.load(Ordering::SeqCst), 0, "an entry is open");
        epoch.close_token();
        assert_eq!(ran.load(Ordering::SeqCst), 1);
        epoch.on_settle(hook(&ran));
        assert_eq!(ran.load(Ordering::SeqCst), 2, "settled already");
        // An entry opened again past a settling (by hand: a settled epoch takes none) holds the hook back.
        epoch.open_token();
        epoch.on_settle(hook(&ran));
        assert_eq!(ran.load(Ordering::SeqCst), 2);
        epoch.close_token();
        assert_eq!(ran.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn inline_and_spilled_tokens_close_every_count() {
        let epochs: Vec<Arc<Epoch>> = (0..4).map(|_: usize| epoch(3)).collect();
        let mut inline: Tokens = Tokens::new();
        inline.push(epochs[0].clone());
        inline.add(epochs[0].clone(), 2);
        inline.add(epochs[1].clone(), 0);
        assert!(!inline.owns_nothing() && inline.0.list().len() == 1);
        let mut spilled: Tokens = Tokens::new();
        for epoch in &epochs[1..] {
            spilled.add(epoch.clone(), 3);
        }
        assert!(spilled.0.list().spilled());
        inline.close();
        spilled.close();
        returned(&epochs);
    }

    #[test]
    fn appended_tokens_close_every_count() {
        let epochs: Vec<Arc<Epoch>> = (0..6).map(|_: usize| epoch(1)).collect();
        // Into an empty list, which takes the other's over; then from an empty one.
        let mut tokens: Tokens = Tokens::new();
        let mut inline: Tokens = Tokens::new();
        inline.push(epochs[0].clone());
        tokens.append(inline);
        tokens.append(Tokens::new());
        // A spilled list into one that holds tokens, and inline into spilled, then spilled into empty.
        let mut spilled: Tokens = Tokens::new();
        for epoch in &epochs[1..4] {
            spilled.push(epoch.clone());
        }
        tokens.append(spilled);
        assert!(tokens.0.list().spilled() && tokens.0.list().len() == 4);
        let mut more: Tokens = Tokens::new();
        more.push(epochs[4].clone());
        tokens.append(more);
        let mut last: Tokens = Tokens::new();
        last.append(tokens);
        last.push(epochs[5].clone());
        assert_eq!(last.epochs().len(), 6);
        last.close();
        returned(&epochs);
    }

    #[test]
    fn appended_tokens_of_one_epoch_share_an_entry() {
        let epochs: Vec<Arc<Epoch>> = (0..2).map(|_: usize| epoch(50)).collect();
        let mut tokens: Tokens = Tokens::new();
        for round in 0..100 {
            let mut run: Tokens = Tokens::new();
            run.push(epochs[round % 2].clone());
            tokens.append(run);
        }
        assert!(tokens.0.list().len() == 2 && !tokens.0.list().spilled(), "an entry per epoch, inline");
        assert_eq!(tokens.0.list().iter().map(|(_, count): &(Arc<Epoch>, u32)| *count).sum::<u32>(), 100);
        tokens.close();
        returned(&epochs);
    }

    #[test]
    fn dropped_tokens_return_every_reference() {
        let epochs: Vec<Arc<Epoch>> = (0..3).map(|_: usize| epoch(1)).collect();
        epochs[0].open_token();
        drop(Tokens::new());
        // Spilled, then emptied: its buffer is freed, though it holds no token.
        let mut spilled: Tokens = Tokens::new();
        for epoch in &epochs {
            spilled.push(epoch.clone());
        }
        let mut holder: Tokens = Tokens::new();
        holder.push(epochs[0].clone());
        let mut emptied: Tokens = Tokens::new();
        emptied.0.swap(&mut spilled.0);
        holder.0.append(&mut emptied.0);
        assert!(emptied.0.list().is_empty() && emptied.0.list().spilled() && !emptied.owns_nothing());
        drop(emptied);
        drop(spilled);
        // Dropped unclosed: a debug build reports it and lets go of the epochs, a release build closes them.
        let dropped: std::thread::Result<()> =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || drop(holder)));
        assert_eq!(dropped.is_err(), cfg!(debug_assertions));
        for epoch in &epochs {
            assert_eq!(Arc::strong_count(epoch), 1, "epoch {} still referred to", epoch.id);
        }
        if cfg!(debug_assertions) {
            // The four tokens the dropped list held were never closed.
            assert_eq!(epochs.iter().map(|epoch: &Arc<Epoch>| epoch.own.load(Ordering::SeqCst)).sum::<usize>(), 3 + 4);
        } else {
            returned(&epochs);
        }
    }
}
