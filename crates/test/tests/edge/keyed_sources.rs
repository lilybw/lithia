// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Keyed source nodes and nodes of fields as their maker runs again: what it gives is compared with what it gave last,
//! so that a write from outside stays until it gives another value (spec §4.7, §10.1, Keyed nodes).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use lithia::{DerivedHandle, Ref, SourceHandle, State, node};

/// Two sources a maker reads: `x`, which its nodes are made from, and `y`, which only runs it again.
fn read() -> (SourceHandle<u32>, SourceHandle<u32>) {
    (node!(1), node!(1))
}

/// Ten times `value`, counted as it starts to load.
async fn load(loads: Arc<AtomicU32>, value: u32) -> u32 {
    loads.fetch_add(1, Ordering::SeqCst);
    value * 10
}

/// As `load`, once `gate` lets it.
async fn gated(gate: Arc<tokio::sync::Semaphore>, loads: Arc<AtomicU32>, value: u32) -> u32 {
    loads.fetch_add(1, Ordering::SeqCst);
    let _permit: Result<tokio::sync::SemaphorePermit<'_>, tokio::sync::AcquireError> = gate.acquire().await;
    value * 10
}

/// The nodes a maker made last.
fn made_by(maker: &DerivedHandle<Vec<SourceHandle<u32>>>) -> Vec<SourceHandle<u32>> {
    maker.get().to_vec()
}

/// What each holds, once it is settled.
async fn held_by(nodes: &[SourceHandle<u32>]) -> Vec<u32> {
    let mut held: Vec<u32> = Vec::new();
    for node in nodes {
        lithia::testing::settled(node).await;
        held.push(*node.get());
    }
    held
}

fn ids(nodes: &[SourceHandle<u32>]) -> Vec<lithia::NodeId> {
    nodes.iter().map(|node: &SourceHandle<u32>| node.id()).collect()
}

/// A value alone, a field's, and one a block emits.
#[lithia::test]
async fn a_write_from_outside_stays_until_the_maker_gives_another_value() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let _ = y.get();
        vec![
            node!(*x.get(), { key: 0u8 }),
            node!((*x.get()), { key: 0u8 }),
            node!(h: *x.get(), { key: 0u8 }).h.clone(),
            node!((h) { emit { h: *x.get() } }, { key: 0u8 }).h.clone(),
            node!({ emit { node: *x.get() } }, { key: 0u8 }),
        ]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!(held_by(&made).await, [1; 5]);
    for node in &made {
        node.set(9);
    }
    y.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made).await, [9; 5], "the maker gave the same value again");
    x.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made).await, [2; 5], "the maker gave another value");
    assert_eq!(ids(&made_by(&maker)), ids(&made));
}

/// What is written last from outside and what the maker gives next may be equal, and the value the maker gives after that
/// is compared with its own.
#[lithia::test]
async fn a_value_given_that_the_node_already_holds_is_still_the_last_given() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let _ = y.get();
        vec![node!(*x.get(), { key: 0u8 }), node!(h: *x.get(), { key: 0u8 }).h.clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    for node in &made {
        node.set(2);
    }
    x.set(2);
    lithia::flush().await;
    for node in &made {
        node.set(7);
    }
    y.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made).await, [7; 2], "2 was given before and is again");
    x.set(1);
    lithia::flush().await;
    assert_eq!(held_by(&made).await, [1; 2]);
}

/// With `no_equals` every value the maker gives is a write, as every `set` is.
#[lithia::test]
async fn with_no_equals_each_run_of_the_maker_writes() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let _ = y.get();
        vec![
            node!(*x.get(), { no_equals, key: 0u8 }),
            node!(h: *x.get() { no_equals }, { key: 0u8 }).h.clone(),
            node!((h { no_equals }) { emit { h: *x.get() } }, { key: 0u8 }).h.clone(),
        ]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    for node in &made {
        node.set(9);
    }
    y.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made).await, [1; 3]);
}

/// A load can't be compared, so what its maker makes it from is: a future alone, a field's, one a block emits, and an
/// async block given what the maker read.
#[lithia::test]
async fn a_load_starts_again_only_as_what_it_is_made_from_changed() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let _ = y.get();
        let id: u32 = *x.get();
        vec![
            node!(load(loads.clone(), *x.get()), { key: 0u8 }),
            node!(h: load(loads.clone(), *x.get()), { key: 0u8 }).h.clone(),
            node!((h) { emit { h: load(loads.clone(), *x.get()) } }, { key: 0u8 }).h.clone(),
            node!(async { load(loads.clone(), *id).await }, { key: 0u8 }),
            node!(h: async { load(loads.clone(), *id).await }, { key: 0u8 }).h.clone(),
        ]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![10; 5], 5));
    y.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![10; 5], 5), "only `y` changed");
    for node in &made {
        node.set(9);
    }
    y.set(3);
    lithia::flush().await;
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![9; 5], 5), "the write stays");
    x.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![20; 5], 10));
    assert_eq!(ids(&made_by(&maker)), ids(&made));
}

/// What a maker reads without naming it has it run no more than a write of its own would: its nodes take the value as it
/// runs again for another reason.
#[lithia::test]
async fn what_a_maker_reads_without_naming_does_not_run_it() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|y| {
        let _ = y.get();
        runs.fetch_add(1, Ordering::SeqCst);
        vec![node!(*x.get(), { key: 0u8 }), node!(h: load(Arc::default(), *x.get()), { key: 0u8 }).h.clone()]
    });
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&maker)).await, [1, 10]);
    x.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&maker)).await, runs.load(Ordering::SeqCst)), (vec![1, 10], 1));
    y.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&maker)).await, runs.load(Ordering::SeqCst)), (vec![2, 20], 2));
}

/// An async block is a body of its own, whether it is the node's, a field's or what a block emits: what it reads without
/// naming it a dependency is left untracked (spec §4.7).
#[lithia::test]
async fn what_an_async_block_reads_without_naming_starts_no_load_again() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let id: u32 = *x.get();
        let _ = y.get();
        let (loads, y): (Arc<AtomicU32>, SourceHandle<u32>) = (loads.clone(), y.clone());
        vec![
            node!(async { load(loads.clone(), *id + *y.get()).await }, { key: 0u8 }),
            node!(h: async { load(loads.clone(), *id + *y.get()).await }, { key: 0u8 }).h.clone(),
            node!({ emit { node: async move { load(loads, id + *y.get()).await } } }, { key: 0u8 }),
        ]
    });
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&maker)).await, loads.load(Ordering::SeqCst)), (vec![20; 3], 3));
    y.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&maker)).await, loads.load(Ordering::SeqCst)), (vec![20; 3], 3));
    x.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&maker)).await, loads.load(Ordering::SeqCst)), (vec![40; 3], 6));
}

/// A block that shows a value until its load is there doesn't show it again while the load is the same.
#[lithia::test]
async fn a_value_shown_until_a_load_is_there_is_not_given_again() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let _ = y.get();
        let store = node!(
            (h) {
                emit { h: 0 };
                emit { h: load(loads.clone(), *x.get()) };
            },
            { key: 0u8 }
        );
        vec![store.h.clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!(held_by(&made).await, [10]);
    y.set(2);
    lithia::flush().await;
    assert_eq!((*made[0].get(), loads.load(Ordering::SeqCst)), (10, 1));
    x.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![20], 2));
}

/// A user's card: turning the page loads the posts alone, so an edit of the profile stays, while one of the posts is
/// replaced by those of the new page.
#[lithia::test]
async fn turning_the_page_of_a_card_keeps_an_edit_of_its_profile() {
    let (id, page): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let [profiles, listings]: [Arc<AtomicU32>; 2] = Default::default();
    let started = || (profiles.load(Ordering::SeqCst), listings.load(Ordering::SeqCst));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|id, page| {
        let (id, page): (u32, u32) = (*id.get(), *page.get());
        let card = node!(
            (profile, posts) {
                emit { profile: load(profiles.clone(), id) };
                emit { posts: load(listings.clone(), id + page) };
            },
            { key: 0u8 }
        );
        vec![card.profile.clone(), card.posts.clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!((held_by(&made).await, started()), (vec![10, 20], (1, 1)));
    for node in &made {
        node.set(99);
    }
    page.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made).await, started()), (vec![99, 30], (1, 2)));
    id.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made).await, started()), (vec![20, 40], (2, 3)), "another user's card");
}

/// Each load of a block goes by what its own expression names, through the plain `let`s of the block. What the block does
/// beside a load, and what it only writes, counts for nothing.
#[lithia::test]
async fn a_load_goes_by_what_its_own_expression_names() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let attempts: SourceHandle<u32> = node!(0);
    let [loads, runs]: [Arc<AtomicU32>; 2] = Default::default();
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let store = node!(
            (by_x, by_y, by_both) {
                attempts.set(runs.fetch_add(1, Ordering::SeqCst) + 1);
                let id = *x.get();
                let request: u32 = id + 1;
                let page: u32 = *y.get();
                emit { by_x: load(loads.clone(), request) };
                emit { by_y: load(loads.clone(), page) };
                emit { by_both: load(loads.clone(), request + page) };
                load(loads.clone(), 5)
            },
            { key: 0u8 }
        );
        vec![store.by_x.clone(), store.by_y.clone(), store.by_both.clone(), store.node.handle().clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!(held_by(&made).await, [20, 10, 30, 50]);
    for node in &made {
        node.set(99);
    }
    x.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![30, 99, 40, 99], 6));
    y.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![30, 20, 50, 99], 8));
    assert_eq!((ids(&made_by(&maker)), *attempts.get()), (ids(&made), 3));
}

/// What a load names that the block binds in another way than by a plain `let` can't be told: anything the block uses counts.
#[lithia::test]
async fn a_load_that_names_a_changing_local_goes_by_all_that_the_block_uses() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let z: SourceHandle<u32> = node!(1);
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y, z| {
        let _ = z.get();
        let store = node!(
            (sum, beside) {
                let mut sum: u32 = 0;
                sum += *x.get();
                emit { sum: load(Arc::default(), sum) };
                emit { beside: load(Arc::default(), *y.get()) };
            },
            { key: 0u8 }
        );
        vec![store.sum.clone(), store.beside.clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    for (changed, held) in [(&z, [99, 99]), (&x, [20, 99]), (&y, [20, 20])] {
        for node in &made {
            node.set(99);
        }
        changed.set(2);
        lithia::flush().await;
        assert_eq!(held_by(&made).await, held);
    }
}

/// Ten times the page, as `load` gives it.
async fn load_page(page: Page) -> u32 {
    page.0 * 10
}

fn turn(page: &mut Page, to: u32) {
    page.0 = to;
}

/// What a load is made from, whose block changes it in one way or another.
#[derive(Clone, Copy, PartialEq, Default)]
struct Page(u32);

impl Page {
    fn numbered(&self) -> (u32, Page) {
        (self.0, *self)
    }

    fn turn(&mut self, to: u32) -> bool {
        self.0 = to;
        true
    }

    /// Loads by its own `self`: as it is, changed by a method, and assigned to.
    fn loaded_by_itself(mut self, to: u32) -> Vec<SourceHandle<u32>> {
        let page: Page = Page(to);
        vec![
            page.loaded(),
            node!((a) { self.turn(to); emit { a: load_page(self) } }, { key: "self.method()" }).a.clone(),
            node!((a) { self.0 = to; emit { a: load_page(self) } }, { key: "self.field =" }).a.clone(),
        ]
    }

    fn loaded(self) -> SourceHandle<u32> {
        node!((a) { emit { a: load_page(self) } }, { key: "self" }).a.clone()
    }
}

/// The sum of the numbers in it. Its arguments are no expressions.
macro_rules! json {
    (null) => { 0 };
    ([$($value:tt),*]) => { 0 $(+ json!($value))* };
    ({ $($key:literal: $value:tt),* }) => { 0 $(+ json!($value))* };
    ({ $key:literal: $value:expr }) => { json!($value) };
    ($value:expr) => { $value.number() };
}

trait Numbered {
    fn number(&self) -> u32;
}

impl Numbered for u32 {
    fn number(&self) -> u32 {
        *self
    }
}

impl Numbered for &str {
    fn number(&self) -> u32 {
        self.len() as u32
    }
}

impl Numbered for HashMap<u32, Page> {
    fn number(&self) -> u32 {
        self.keys().sum()
    }
}

/// Neither `Clone` nor `PartialEq`.
struct Sent(u32);

impl Numbered for Sent {
    fn number(&self) -> u32 {
        self.0
    }
}

/// Statements of another's, whose `let`s the block sees.
macro_rules! bindings {
    ($($statements:tt)*) => { $($statements)* };
}

/// However a block comes from `x` to what its load names, the load follows `x`: one case for each way, under its key.
#[lithia::test]
async fn a_load_follows_what_its_block_makes_it_from() {
    let (x, _): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x| {
        let to: u32 = *x.get();
        let [mut turned, mut deeper, mut assigned, mut lent]: [Page; 4] = Default::default();
        let (zero, mut count): (u32, u32) = (0, 0);
        let (user, mut held): (User, Held) = (User { id: to }, Held { user: User { id: 0 } });
        let mut loads: Vec<SourceHandle<u32>> = vec![
            node!((a) { turned.turn(to); emit { a: load_page(turned) } }, { key: "method" }).a.clone(),
            node!((a) { if to > 0 { { deeper.turn(to); } } emit { a: load_page(deeper) } }, { key: "deeper" })
                .a
                .clone(),
            node!((a) { assigned = Page(to); emit { a: load_page(assigned) } }, { key: "=" }).a.clone(),
            node!((a) { held.user = user.clone(); emit { a: load_page(Page(held.user.id)) } }, { key: "field =" })
                .a
                .clone(),
            user.loaded(),
            node!((a) { turn(&mut lent, to); emit { a: load_page(lent) } }, { key: "&mut" }).a.clone(),
            node!((a) { count += to; emit { a: load_page(Page(count)) } }, { key: "+=" }).a.clone(),
            node!(
                (a) {
                    let mut own: Page = Page::default();
                    let _turned: bool = own.turn(to);
                    emit { a: load_page(own) }
                },
                { key: "let mut" }
            )
            .a
            .clone(),
            node!((a) { let (zero, _) = (zero + to, 0); emit { a: load_page(Page(zero)) } }, { key: "pattern" })
                .a
                .clone(),
            node!(
                (a) {
                    let own: u32 = to;
                    {
                        let own: u32 = 0;
                        let _ = own;
                    }
                    emit { a: load_page(Page(own)) }
                },
                { key: "shadowed" }
            )
            .a
            .clone(),
            node!((a) { let by = |more: u32| Page(to + more); emit { a: load_page(by(0)) } }, { key: "closure" })
                .a
                .clone(),
            node!(
                (a) {
                    let own: u32 = to;
                    macro_rules! own_page {
                        () => {
                            load_page(Page(own))
                        };
                    }
                    emit { a: own_page!() }
                },
                { key: "macro_rules!" }
            )
            .a
            .clone(),
            node!((a) { let own: u32 = to; emit { a: load_page(Page(json!({ "own": own }))) } }, { key: "json!" })
                .a
                .clone(),
            node!((a) { bindings! { let own: u32 = to; } emit { a: load_page(Page(own)) } }, { key: "bindings!" })
                .a
                .clone(),
            node!(
                (_a) {
                    emit { _a: 0u32 };
                    if to == 1 {
                        return load_page(Page(1));
                    }
                    load_page(Page(2))
                },
                { key: "return" }
            )
            .node
            .handle()
            .clone(),
        ];
        loads.extend(Page::default().loaded_by_itself(to));
        loads
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!(held_by(&made).await, [10; 18]);
    x.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made).await, [20; 18]);
}

/// What the pieces of an app reach through one struct, which can't be compared: neither can its `client`.
#[derive(Clone)]
struct App {
    user: User,
    page: SourceHandle<u32>,
    shown: SourceHandle<u32>,
    client: Client,
}

#[derive(Clone)]
struct User {
    id: u32,
}

impl User {
    fn number(&self) -> u32 {
        self.id
    }

    /// Loads by a field of a `self` that the block uses whole too.
    fn loaded(&self) -> SourceHandle<u32> {
        node!((a) { let _: u32 = self.number(); emit { a: load_page(Page(self.id)) } }, { key: "whole" }).a.clone()
    }
}

/// Holds a struct that a block replaces.
struct Held {
    user: User,
}

#[derive(Clone)]
struct Client;

impl Client {
    fn note(&self) {}
}

impl App {
    fn card(&self) -> SourceHandle<u32> {
        node!((a) { self.shown.set(self.user.id); emit { a: load_page(Page(self.user.id)) } }, { key: "self" })
            .a
            .clone()
    }

    fn posted(&self) -> SourceHandle<u32> {
        node!((a) { emit { a: load_page(Page(json!({ "id": self.user.id }))) } }, { key: "json!" }).a.clone()
    }
}

/// A maker that gives what `pieces` makes of an `App` of its own each time it runs: for a new id, page or `y`.
fn maker_of<T: Default + Send + Sync + 'static>(
    pieces: impl Fn(App) -> T + Send + Sync + 'static,
) -> (DerivedHandle<T>, [SourceHandle<u32>; 3]) {
    let [id, page, y, shown]: [SourceHandle<u32>; 4] = std::array::from_fn(|_: usize| node!(1));
    let maker: DerivedHandle<T> = node!(|id, page, y| {
        let _ = (page.get(), y.get());
        pieces(App { user: User { id: *id.get() }, page: page.clone(), shown: shown.clone(), client: Client })
    });
    (maker, [id, page, y])
}

/// Of a struct a load names the fields it uses, `self`'s too: another that changed or can't be compared starts no load.
#[lithia::test]
async fn a_load_goes_by_the_fields_that_its_expression_names() {
    let (maker, [id, page, y]): (DerivedHandle<Vec<SourceHandle<u32>>>, [SourceHandle<u32>; 3]) =
        maker_of(|app: App| {
            let two = node!(
                (of_user, of_page) {
                    app.client.note();
                    emit { of_user: load_page(Page(app.user.id)), of_page: load_page(Page(*app.page.get())) };
                },
                { key: 0u8 }
            );
            let whole: App = app.clone();
            let passed_on = node!((a) { emit { a: load_page(page_of(&whole)) } }, { key: 1u8 });
            vec![app.card(), two.of_user.clone(), two.of_page.clone(), passed_on.a.clone()]
        });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!(held_by(&made).await, [10; 4]);
    for (changed, held) in [(&y, [9, 9, 9, 10]), (&page, [9, 9, 20, 20]), (&id, [20, 20, 9, 20])] {
        made.iter().for_each(|node: &SourceHandle<u32>| node.set(9));
        changed.set(2);
        lithia::flush().await;
        assert_eq!(held_by(&made).await, held);
    }
}

fn page_of(app: &App) -> Page {
    Page(*app.page.get())
}

/// A field that can't be compared goes by what holds it: the same `Arc` is the same, though a node in it goes by its value.
#[lithia::test]
async fn a_field_that_cannot_be_compared_goes_by_what_holds_it() {
    struct Shared {
        numbered: std::sync::Mutex<u32>,
        page: SourceHandle<u32>,
    }
    let page: SourceHandle<u32> = node!(1);
    let y: SourceHandle<u32> = node!(1);
    let shared: Arc<Shared> = Arc::new(Shared { numbered: std::sync::Mutex::new(1), page: page.clone() });
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|page, y| {
        let _ = (page.get(), y.get());
        let two = node!(
            (by_field, by_both) {
                let number: u32 = *shared.numbered.lock().unwrap();
                emit { by_field: load_page(Page(number)), by_both: load_page(Page(number * *shared.page.get())) };
            },
            { key: 0u8 }
        );
        vec![two.by_field.clone(), two.by_both.clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    for (changed, held) in [(&y, [9, 9]), (&page, [9, 20])] {
        made.iter().for_each(|node: &SourceHandle<u32>| node.set(9));
        changed.set(2);
        lithia::flush().await;
        assert_eq!(held_by(&made).await, held);
    }
}

/// A keyed derived node and a keyed async block, once made.
type Pieces = Option<(DerivedHandle<u32>, SourceHandle<u32>)>;

/// A keyed derived node and an async block that use fields of a struct start over as one of those changes.
#[lithia::test]
async fn a_keyed_body_goes_by_the_fields_that_it_uses() {
    let runs: Arc<[AtomicU32; 2]> = Arc::default();
    let counted: Arc<[AtomicU32; 2]> = Arc::clone(&runs);
    let (maker, [id, _, y]): (DerivedHandle<Pieces>, [SourceHandle<u32>; 3]) = maker_of(move |app: App| {
        let page: SourceHandle<u32> = app.page.clone();
        let runs: Arc<[AtomicU32; 2]> = Arc::clone(&counted);
        let derived: DerivedHandle<u32> = node!(
            |page| { runs[0].fetch_add(1, Ordering::SeqCst); app.user.id * 10 + *page.get() },
            { key: 0u8 }
        );
        let loaded: SourceHandle<u32> = node!(
            async { runs[1].fetch_add(1, Ordering::SeqCst); load_page(Page(app.user.id)).await },
            { key: 1u8 }
        );
        Some((derived, loaded))
    });
    for (changed, held, ran) in [(&y, 11, 1), (&id, 21, 2)] {
        lithia::flush().await;
        changed.set(2);
        lithia::testing::settled(&maker).await;
        let (derived, loaded): (DerivedHandle<u32>, SourceHandle<u32>) = (*maker.get()).clone().expect("made");
        lithia::testing::settled(&derived).await;
        lithia::testing::settled(&loaded).await;
        assert_eq!((*derived.get(), *loaded.get()), (held, held / 10 * 10));
        assert_eq!(runs.each_ref().map(|runs: &AtomicU32| runs.load(Ordering::SeqCst)), [ran, ran]);
    }
}

/// A name after a key among a macro's tokens counts, `self` too, in a load and in a derived node's body.
#[lithia::test]
async fn a_keyed_node_goes_by_the_values_of_a_macros_keys() {
    let (maker, [id, page, y]): (DerivedHandle<Vec<Pieces>>, [SourceHandle<u32>; 3]) = maker_of(|app: App| {
        let (id, page): (u32, SourceHandle<u32>) = (app.user.id, app.page.clone());
        let sent: Sent = Sent(id);
        vec![
            Some((
                node!(|page| json!({ "id": id, "page": (*page.get() / 9) }) * 10, { key: 0u8 }),
                node!((a) { emit { a: load_page(Page(json!({ "id": id }))) } }, { key: 1u8 }).a.clone(),
            )),
            Some((
                node!(|page| json!({ "user": { "id": id }, "none": null, "page": (*page.get() / 9) }) * 10, { key: 2u8 }),
                node!((a) { emit { a: load_page(Page(json!({ "user": { "id": id }, "none": [null] }))) } }, { key: 3u8 })
                    .a
                    .clone(),
            )),
            Some((node!(|page| json!([null, id, (*page.get() / 9)]) * 10, { key: 4u8 }), app.posted())),
            Some((
                node!((a) { emit { a: load_page(Page(json!({ "sent": sent }))) } }, { key: 5u8 }).a.clone(),
                Sent(id),
            ))
            .map(|(loaded, sent): (SourceHandle<u32>, Sent)| {
                (node!(|page| json!({ "sent": sent, "page": (*page.get() / 9) }) * 10, { key: 6u8 }), loaded)
            }),
        ]
    });
    for (changed, held) in [(&y, 10), (&page, 10), (&id, 20)] {
        changed.set(2);
        lithia::testing::settled(&maker).await;
        for (derived, loaded) in maker.get().iter().flatten() {
            lithia::testing::settled(derived).await;
            lithia::testing::settled(loaded).await;
            assert_eq!((*derived.get(), *loaded.get()), (held, held));
        }
    }
}

/// A field after a macro's key counts by itself, not with all that holds it, which can't be compared.
#[lithia::test]
async fn a_load_goes_by_the_field_after_a_macros_key() {
    let (maker, [id, _, y]): (DerivedHandle<Vec<SourceHandle<u32>>>, [SourceHandle<u32>; 3]) =
        maker_of(|app: App| vec![app.posted()]);
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!(held_by(&made).await, [10]);
    for (changed, held) in [(&y, 9), (&id, 20)] {
        made[0].set(9);
        changed.set(2);
        lithia::flush().await;
        assert_eq!(held_by(&made).await, [held]);
    }
}

/// What a macro's key names decides for the load it stands in alone: another goes by its own use of the same handle.
#[lithia::test]
async fn a_load_goes_by_its_own_use_of_what_a_macros_key_names_too() {
    let (n, m): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|n, m| {
        let _ = (n.get(), m.get());
        let [first, second]: [SourceHandle<u32>; 2] = std::array::from_fn(|_: usize| n.clone());
        let (n, m): (SourceHandle<u32>, SourceHandle<u32>) = (first, m.clone());
        let at_once = node!(
            (a, b) {
                emit { a: load_page(Page(*n.get())) };
                emit { b: async move { load_page(Page(json!({ "n": *n.get() }))).await } };
            },
            { key: 0u8 }
        );
        let n: SourceHandle<u32> = second;
        let once_polled = node!(
            (a, b) {
                emit { b: load_page(Page(json!({ "n": n.get() }))) };
                emit { a: async move { load_page(Page(*n.get())).await } };
            },
            { key: 1u8 }
        );
        let by_node =
            node!((a) { emit { a: async move { load_page(Page(json!({ "m": m.get() }))).await } } }, { key: 2u8 });
        vec![at_once.a.clone(), once_polled.a.clone(), once_polled.b.clone(), by_node.a.clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!(held_by(&made).await, [10; 4]);
    for (changed, held) in [(&m, [9, 9, 9, 9]), (&n, [20, 9, 20, 9])] {
        made.iter().for_each(|node: &SourceHandle<u32>| node.set(9));
        changed.set(2);
        lithia::flush().await;
        assert_eq!(held_by(&made).await, held);
    }
}

/// The whole value after a macro's key counts, commas in it included, but no name that it binds itself.
#[lithia::test]
async fn a_load_goes_by_the_whole_value_after_a_macros_key() {
    let (maker, [id, _, y]): (DerivedHandle<Vec<SourceHandle<u32>>>, [SourceHandle<u32>; 3]) = maker_of(|app: App| {
        let id: u32 = app.user.id;
        let pages: [Page; 1] = [Page(id)];
        let summed = node!(
            (a) {
                let sum: u32 = json!({ "pages": pages.iter().map(|page: &Page| json!({ "id": page.0 })).fold(0, u32::max) });
                emit { a: load_page(Page(sum)) };
            },
            { key: 0u8 }
        );
        let doubled = node!(
            (a) {
                let twice: u32 = json!({ "page": { let twice: u32 = id * 2; json!({ "id": twice }) } });
                emit { a: load_page(Page(twice / 2)) };
            },
            { key: 1u8 }
        );
        let numbered = node!(
            (a) {
                let numbers: u32 = json!({ "pages": pages.iter().map(Page::numbered).collect::<HashMap<_, _>>() });
                emit { a: load_page(Page(numbers)) };
            },
            { key: 2u8 }
        );
        let raw = node!((a) { emit { a: load_page(Page(json!({ r#"id"#: id }))) } }, { key: 3u8 });
        vec![summed.a.clone(), doubled.a.clone(), numbered.a.clone(), raw.a.clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!(held_by(&made).await, [10; 4]);
    for (changed, held) in [(&y, 9), (&id, 20)] {
        made.iter().for_each(|node: &SourceHandle<u32>| node.set(9));
        changed.set(2);
        lithia::flush().await;
        assert_eq!(held_by(&made).await, [held; 4]);
    }
}

/// Borrowed text and slices that a keyed block names, in a field too, count by what they hold.
#[lithia::test]
async fn a_load_goes_by_what_the_text_it_borrows_holds() {
    struct Card<'a> {
        title: &'a str,
    }
    impl Card<'_> {
        fn loaded(&self) -> SourceHandle<u32> {
            node!((a) { emit { a: load_page(numbered(self.title)) } }, { key: "field" }).a.clone()
        }
    }
    fn numbered(title: &str) -> Page {
        Page(title.len() as u32)
    }
    fn loaded(title: &str, bytes: &[u8]) -> Vec<SourceHandle<u32>> {
        let twice: &&str = &title;
        vec![
            node!((a) { emit { a: load_page(numbered(title)) } }, { key: "text" }).a.clone(),
            node!((a) { emit { a: load_page(numbered(twice)) } }, { key: "&&" }).a.clone(),
            node!((a) { emit { a: load_page(Page(bytes.len() as u32)) } }, { key: "slice" }).a.clone(),
            node!((a) { emit { a: load_page(Page(json!({ "title": title }))) } }, { key: "json!" }).a.clone(),
            Card { title }.loaded(),
        ]
    }
    let (maker, [id, _, y]): (DerivedHandle<Vec<SourceHandle<u32>>>, [SourceHandle<u32>; 3]) = maker_of(|app: App| {
        let title: String = "a".repeat(app.user.id as usize);
        loaded(&title, title.as_bytes())
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!(held_by(&made).await, [10; 5]);
    for (changed, held) in [(&y, 9), (&id, 20)] {
        made.iter().for_each(|node: &SourceHandle<u32>| node.set(9));
        changed.set(2);
        lithia::flush().await;
        assert_eq!(held_by(&made).await, [held; 5]);
    }
}

/// A body takes what a macro's key names as it is, so it need not be `Clone`; `null` is no name.
#[lithia::test]
async fn a_body_takes_a_value_after_a_macros_key_without_clone() {
    let (x, _): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let sent: Sent = Sent(4);
    let sum: DerivedHandle<u32> = node!(|x| json!({ "sent": sent, "none": [null], "x": (*x.get()) }));
    lithia::testing::settled(&sum).await;
    assert_eq!(*sum.get(), 5);
}

/// Two places in the code give two loads, though neither names what decides between them.
#[lithia::test]
async fn a_load_from_another_place_in_the_code_starts() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let store = node!(
            (out) {
                let _: u32 = *y.get();
                if *x.get() == 1 {
                    emit { out: load(loads.clone(), 7) };
                } else {
                    emit { out: load(loads.clone(), 8) };
                }
            },
            { key: 0u8 }
        );
        vec![store.out.clone()]
    });
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&maker)).await, [70]);
    for (changed, value) in [(&x, 2), (&y, 2), (&x, 3)] {
        changed.set(value);
        lithia::flush().await;
        assert_eq!((held_by(&made_by(&maker)).await, loads.load(Ordering::SeqCst)), (vec![80], 2));
    }
}

/// Loads under way go on beside one that starts again, and what their code emits elsewhere lands.
#[lithia::test]
async fn a_load_under_way_goes_on_beside_one_that_starts_again() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let gate: Arc<tokio::sync::Semaphore> = Arc::new(tokio::sync::Semaphore::new(0));
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x| {
        let id: u32 = *y.get();
        let (gate, loads): (Arc<tokio::sync::Semaphore>, Arc<AtomicU32>) = (gate.clone(), loads.clone());
        let store = node!(
            (b, c, d: u32) {
                emit { b: load(Arc::default(), *x.get()) };
                emit { node: gated(gate.clone(), loads.clone(), id) };
                emit {
                    c: async move {
                        let loaded: u32 = gated(gate, loads, id).await;
                        emit { d: loaded + 1 };
                        loaded
                    }
                };
            },
            { key: 0u8, init: 0u32 }
        );
        vec![store.b.clone(), store.c.clone(), store.d.clone(), store.node.handle().clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    lithia_test::until(|| *made[0].get() == 10).await;
    x.set(2);
    lithia_test::until(|| *made[0].get() == 20).await;
    gate.add_permits(4);
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![20, 10, 11, 10], 2));
}

/// `update` and `modify` hand a block the node's value, so its loads may be made of it: a read. What a `macro_rules!`
/// names isn't seen.
#[lithia::test]
async fn what_a_block_updates_it_reads_and_what_a_macro_names_it_does_not() {
    let x: SourceHandle<u32> = node!(1);
    let (n, loads): (SourceHandle<u32>, Arc<AtomicU32>) = (x.clone(), Arc::new(AtomicU32::new(0)));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x| {
        let given: u32 = *x.get();
        macro_rules! named_by_a_macro {
            () => {
                given
            };
        }
        vec![
            node!({ let mut seen: u32 = 0; n.update(|n: &u32| { seen = *n; *n });
                emit { node: load(loads.clone(), seen) } }, { key: 0u8 }),
            node!({ let mut seen: u32 = 0; n.node.update(|n: &u32| { seen = *n; *n });
                emit { node: load(loads.clone(), seen) } }, { key: 0u8 }),
            node!({ let mut seen: u32 = 0; n.modify(|n: &mut u32| seen = *n);
                emit { node: load(loads.clone(), seen) } }, { key: 0u8 }),
            node!({ let mut seen: u32 = 0; n.node.modify(|n: &mut u32| seen = *n);
                emit { node: load(loads.clone(), seen) } }, { key: 0u8 }),
            node!({ emit { node: load(loads.clone(), named_by_a_macro!()) } }, { key: 0u8 }),
        ]
    });
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&maker)).await, [10; 5]);
    x.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&maker)).await, [20, 20, 20, 20, 10]);
}

/// In a loop the last emit is what the output was given, and an output whose branch isn't taken is given nothing: a write
/// from outside stays.
#[lithia::test]
async fn an_output_is_given_the_last_of_a_loop_and_nothing_where_its_branch_is_not_taken() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x, y| {
        let store = node!(
            (last, first_only) {
                for id in 0..=*x.get() {
                    emit { last: load(loads.clone(), id) };
                }
                if *y.get() == 1 {
                    emit { first_only: load(loads.clone(), 7) };
                }
            },
            { key: 0u8 }
        );
        vec![store.last.clone(), store.first_only.clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!(held_by(&made).await, [10, 70]);
    for node in &made {
        node.set(99);
    }
    y.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made).await, [10, 99]);
    x.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made).await, [20, 99]);
}

/// Loads under way go on as the maker runs again for what the block doesn't use, one that the code of another gave the node
/// too, and what their code emits elsewhere lands.
#[lithia::test]
async fn loads_under_way_go_on_while_nothing_the_block_uses_changes() {
    let y: SourceHandle<u32> = node!(1);
    let gate: Arc<tokio::sync::Semaphore> = Arc::new(tokio::sync::Semaphore::new(0));
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|y| {
        let _ = y.get();
        let store = node!(
            (c, d: u32, e: u32) {
                let (gate, loads): (Arc<tokio::sync::Semaphore>, Arc<AtomicU32>) = (gate.clone(), loads.clone());
                emit {
                    c: async move {
                        emit { node: gated(gate.clone(), loads.clone(), 3) };
                        let loaded: u32 = gated(gate, loads, 1).await;
                        emit { d: loaded + 1 };
                        emit { e: async move { loaded + 2 } };
                        loaded
                    }
                };
                5
            },
            { key: 0u8 }
        );
        vec![store.c.clone(), store.d.clone(), store.e.clone(), store.node.handle().clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    lithia_test::until(|| loads.load(Ordering::SeqCst) == 2).await;
    y.set(2);
    lithia::flush().await;
    gate.add_permits(4);
    assert_eq!((held_by(&made).await, loads.load(Ordering::SeqCst)), (vec![10, 11, 12, 30], 2));
}

/// A load ended by a block that gave the node nothing isn't one that goes on: given again, it starts again.
#[lithia::test]
async fn a_load_that_has_ended_starts_again_as_it_is_given_again() {
    let x: SourceHandle<u32> = node!(1);
    let gate: Arc<tokio::sync::Semaphore> = Arc::new(tokio::sync::Semaphore::new(0));
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x| {
        let loaded = node!(
            {
                if *x.get() != 2 {
                    emit { node: gated(gate.clone(), Arc::default(), 7) };
                }
            },
            { key: 0u8, init: 1 }
        );
        vec![loaded]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    let shows = || (*made[0].node.state().get(), *made[0].get());
    for (value, state) in [(2, lithia::State::Ready), (3, lithia::State::Pending)] {
        x.set(value);
        lithia_test::until(|| shows() == (state, 1)).await;
    }
    gate.add_permits(1);
    lithia_test::until(|| shows() == (lithia::State::Ready, 70)).await;
}

/// A load that a caller handed to the node goes on as its maker, whose block gives the node nothing, runs again.
#[lithia::test]
async fn a_load_from_outside_goes_on_as_the_block_gives_its_node_nothing() {
    let (x, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|x| {
        let store = node!(
            (b) {
                emit { b: load(Arc::default(), *x.get()) };
                if *x.get() == 0 {
                    emit { node: 5 };
                }
            },
            { key: 0u8, init: 1 }
        );
        vec![store.b.clone(), store.node.handle().clone()]
    });
    lithia::flush().await;
    let made: Vec<SourceHandle<u32>> = made_by(&maker);
    let gate: Arc<tokio::sync::Semaphore> = Arc::new(tokio::sync::Semaphore::new(0));
    made[1].load(gated(gate.clone(), Arc::default(), *y.get()));
    x.set(2);
    lithia_test::until(|| *made[0].get() == 20).await;
    gate.add_permits(1);
    assert_eq!(held_by(&made).await, [20, 10]);
}

/// Rows that load by their id load once each, however often their list changes.
#[lithia::test]
async fn the_rows_of_a_keyed_list_load_once_each() {
    let rows: SourceHandle<Vec<u32>> = node!(vec![1, 2]);
    let loads: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let list: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|rows| {
        let mut made: Vec<SourceHandle<u32>> = Vec::new();
        for &id in rows.get().iter() {
            made.push(node!(load(loads.clone(), id), { key: id }));
        }
        made
    });
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&list)).await, [10, 20]);
    rows.set(vec![3, 2, 1]);
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&list)).await, loads.load(Ordering::SeqCst)), (vec![30, 20, 10], 3));
}

static CALLS: AtomicU32 = AtomicU32::new(0);

async fn five() -> u32 {
    CALLS.fetch_add(1, Ordering::SeqCst);
    5
}

/// A function's name captures nothing, so its future is loaded once.
#[lithia::test]
async fn a_function_named_as_a_keyed_nodes_value_loads_once() {
    let y: SourceHandle<u32> = node!(1);
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|y| {
        let _ = y.get();
        vec![node!(five, { key: 0u8 })]
    });
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&maker)).await, [5]);
    y.set(2);
    lithia::flush().await;
    assert_eq!((held_by(&made_by(&maker)).await, CALLS.load(Ordering::SeqCst)), (vec![5], 1));
}

/// A plain block runs in each run of its maker, so what else it does is done again.
#[lithia::test]
async fn a_keyed_block_runs_as_often_as_its_maker() {
    let y: SourceHandle<u32> = node!(1);
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let _maker: DerivedHandle<()> = node!(|y| {
        let _ = y.get();
        node!((h) { runs.fetch_add(1, Ordering::SeqCst); emit { h: 1u32 } }, { key: 0u8 });
    });
    lithia::flush().await;
    y.set(2);
    lithia::flush().await;
    assert_eq!(runs.load(Ordering::SeqCst), 2);
}

/// Every kind of field is found again: a value, a node made from two others, a nested node of fields, and a node given.
#[lithia::test]
async fn a_keyed_node_of_fields_is_found_again_whatever_its_fields_are() {
    let (n, y): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let given: SourceHandle<u32> = node!(4);
    let runs: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    type Made = (Vec<SourceHandle<u32>>, Option<DerivedHandle<u32>>);
    let maker: DerivedHandle<Made> = node!(|n, y| {
        let _ = y.get();
        let store = node!(
            w: 2u32,
            h: *n.get(),
            area: |w, h| {
                runs.fetch_add(1, Ordering::SeqCst);
                *w.get() * *h.get()
            },
            at: node!(left: 3u32),
            given: given.clone(),
            { key: 0u8 },
        );
        (vec![store.w.clone(), store.h.clone(), store.at.left.clone(), store.given.clone()], Some(store.area.clone()))
    });
    lithia::flush().await;
    let made: Ref<Made> = maker.get();
    let (sources, area): (&Vec<SourceHandle<u32>>, &DerivedHandle<u32>) = (&made.0, made.1.as_ref().expect("made"));
    assert_eq!((held_by(sources).await, *area.get()), (vec![2, 1, 3, 4], 2));
    sources[0].set(9);
    sources[1].set(9);
    sources[2].set(9);
    lithia::flush().await;
    assert_eq!((*area.get(), runs.load(Ordering::SeqCst)), (81, 2));
    y.set(2);
    lithia::flush().await;
    assert_eq!((held_by(sources).await, *area.get()), (vec![9, 9, 9, 4], 81));
    assert_eq!(runs.load(Ordering::SeqCst), 2, "nothing `area` reads changed");
    n.set(5);
    lithia::flush().await;
    assert_eq!((held_by(sources).await, *area.get()), (vec![9, 5, 9, 4], 45), "`h` alone was given another value");
    let again: Ref<Made> = maker.get();
    assert_eq!(ids(&again.0), ids(sources));
    assert_eq!(again.1.as_ref().expect("made").id(), area.id());
}

/// Whether comparing two `Fragile` panics.
static FRAGILE_PANICS: AtomicBool = AtomicBool::new(false);

/// A number that cannot always be compared.
#[derive(Clone, Default)]
struct Fragile(u32);

impl PartialEq for Fragile {
    fn eq(&self, other: &Fragile) -> bool {
        assert!(!FRAGILE_PANICS.load(Ordering::SeqCst), "compared");
        self.0 == other.0
    }
}

/// A comparator that panics as its maker gives a value again leaves what was given last to compare the next with.
#[lithia::test]
async fn a_comparator_that_panics_loses_nothing_the_maker_gave() {
    let y: SourceHandle<u32> = node!(1);
    let maker: DerivedHandle<Option<SourceHandle<Fragile>>> = node!(
        |y| {
            let _ = y.get();
            Some(node!(Fragile(1), { key: 1u32 }))
        },
        { no_equals },
    );
    lithia::flush().await;
    let made: SourceHandle<Fragile> = (*maker.get()).clone().expect("made");
    made.set(Fragile(50));
    lithia::flush().await;
    FRAGILE_PANICS.store(true, Ordering::SeqCst);
    y.set(2);
    lithia::flush().await;
    assert!(maker.node.state().get() == State::Failed, "its run compared the two");
    FRAGILE_PANICS.store(false, Ordering::SeqCst);
    y.set(3);
    lithia::flush().await;
    let again: SourceHandle<Fragile> = (*maker.get()).clone().expect("made");
    assert_eq!((again.get().0, again.id() == made.id()), (50, true));
}

/// A field with a key of its own, in a node of fields without one, stays as long as its key does.
#[lithia::test]
async fn a_field_with_a_key_stays_though_its_node_is_made_anew() {
    let (id, title): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|id, title| {
        let store = node!(title: *title.get(), draft: 0u32 { key: *id.get() });
        vec![store.title.clone(), store.draft.clone()]
    });
    lithia::flush().await;
    let first: Vec<SourceHandle<u32>> = made_by(&maker);
    first[1].set(7);
    title.set(2);
    lithia::flush().await;
    let second: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!(held_by(&second).await, [2, 7]);
    assert_ne!(first[0].id(), second[0].id(), "the rest is made anew");
    id.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&maker)).await, [2, 0]);
}

/// A field's own key says for that field alone, whatever its node's is.
#[lithia::test]
async fn a_field_with_a_key_starts_over_though_its_node_stays() {
    let (user, name): (SourceHandle<u32>, SourceHandle<u32>) = read();
    let maker: DerivedHandle<Vec<SourceHandle<u32>>> = node!(|user, name| {
        let table = node!(name: *name.get(), page: 1u32 { key: *user.get() }, { key: "table" });
        vec![table.name.clone(), table.page.clone()]
    });
    lithia::flush().await;
    let first: Vec<SourceHandle<u32>> = made_by(&maker);
    first[1].set(7);
    name.set(2);
    lithia::flush().await;
    assert_eq!(held_by(&made_by(&maker)).await, [2, 7]);
    user.set(2);
    lithia::flush().await;
    let last: Vec<SourceHandle<u32>> = made_by(&maker);
    assert_eq!(held_by(&last).await, [2, 1]);
    assert_eq!(last[0].id(), first[0].id());
}

/// The key of a node of fields is evaluated once, whatever number of fields shares it.
#[lithia::test]
async fn the_key_of_a_node_of_fields_is_evaluated_once() {
    let y: SourceHandle<u32> = node!(1);
    let keys: Arc<AtomicU32> = Arc::new(AtomicU32::new(0));
    let _maker: DerivedHandle<()> = node!(|y| {
        let _ = y.get();
        node!(a: 1u32, b: |a| *a.get(), c: node!(d: 2u32), { key: { keys.fetch_add(1, Ordering::SeqCst); 0u8 } });
    });
    lithia::flush().await;
    assert_eq!(keys.load(Ordering::SeqCst), 1);
}
