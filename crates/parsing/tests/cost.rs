// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What naming each site of a module costs as the module grows: each `node!` names its own site, and `types!()`
//! lists the module's, so the work per site must not grow with the number of sites (spec §4.3).

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use lithia_parsing::{FileSites, Naming, Site};

/// The system allocator, counting the bytes each thread asks for.
struct Counting;

thread_local! {
    static ASKED: Cell<usize> = const { Cell::new(0) };
}

/// Adds `bytes` to this thread's count, unless the thread is being torn down.
fn count(bytes: usize) {
    let _ = ASKED.try_with(|asked: &Cell<usize>| asked.set(asked.get() + bytes));
}

// SAFETY: every call is passed to `System` unchanged; counting allocates nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count(new_size);
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// A module of `sites` named sub-graphs, one per function, as a generated file may hold.
fn module(sites: usize) -> String {
    let mut source: String = String::from("lithia::types!();\n");
    for at in 0..sites {
        source.push_str(&format!(
            "fn make_{at}() -> T{at} {{\n    let g: T{at} = node!(pub a: u32 = {at}, pub b: u32 = |a| *a.get() + 1);\n    g\n}}\n"
        ));
    }
    source
}

/// The bytes this thread asks for while every site of a module of `sites` is named, as its `node!`s and its
/// `types!()` name them, once the file is read.
fn asked(sites: usize) -> usize {
    let file: FileSites = FileSites::parse(&module(sites)).expect("parses");
    let before: usize = ASKED.with(Cell::get);
    for site in file.sites() {
        let naming: Naming = Naming::of(&file, site);
        assert!(naming.named.is_some_and(|named: lithia_parsing::Named| named.taken.is_none()));
    }
    let named: Vec<Site> = file.module_named(&[]);
    assert_eq!((named.len(), file.module_collisions(&[]).len()), (sites, 0));
    ASKED.with(Cell::get) - before
}

#[test]
fn naming_a_modules_sites_costs_in_proportion_to_their_number() {
    let (small, large): (usize, usize) = (asked(150), asked(300));
    // Twice the sites, twice the work; a cost per site that grows with the module would be four times.
    assert!(large * 10 < small * 30, "{small} bytes for 150 sites, {large} for 300");
}
