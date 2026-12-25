// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What naming each site of a module costs as the module grows: the work per site must not grow with the number of
//! sites (spec §4.3).

// Each `node!` names its own site, reading its file through the cache, and `types!()` lists the module's.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use lithia_parsing::site::{FileSites, Naming, Site, bytes_read, looked_at};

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
        assert!(naming.named.is_some_and(|named: lithia_parsing::site::NamedTypeInfo| named.taken.is_none()));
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

/// A module of `sites` named sub-graphs whose first field is given by name, its type said by the `let` it is bound by,
/// which reading the file resolves.
fn untyped(sites: usize) -> String {
    let mut source: String = String::from("lithia::types!();\n");
    for at in 0..sites {
        source.push_str(&format!(
            "fn make_{at}() -> T{at} {{\n    let start = {at}u32;\n    let g: T{at} = node!(pub a: start, pub b: u32 = \
             |a| *a.get() + 1);\n    g\n}}\n"
        ));
    }
    source
}

#[test]
fn reading_a_file_resolves_each_name_in_steps_that_do_not_grow_with_the_file() {
    let looked = |sites: usize| -> usize {
        let source: String = untyped(sites);
        let before: usize = looked_at();
        let file: FileSites = FileSites::parse(&source).expect("parses");
        let steps: usize = looked_at() - before;
        let said: bool = file.sites().iter().all(|site: &Site| {
            site.inferred.iter().any(|field: &lithia_parsing::site::Inferred| field.ty.as_deref() == Some("u32"))
        });
        assert!(said, "each first field's type is found through its `let`");
        steps
    };
    let (small, large): (usize, usize) = (looked(150), looked(300));
    assert!(large * 10 < small * 30, "{small} scopes and bindings looked at for 150 sites, {large} for 300");
}

/// A scratch file of this process, removed when dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _: std::io::Result<()> = std::fs::remove_file(&self.0);
    }
}

/// The bytes read while each `node!` of a file of `sites` names its site, as each call does through the cache, the
/// file written long before, so its time says it is unchanged.
fn read_by_calls(sites: usize) -> usize {
    let source: String = module(sites);
    let scratch: Scratch = Scratch(std::env::temp_dir().join(format!("lithia-cost-{sites}-{}.rs", std::process::id())));
    std::fs::write(&scratch.0, &source).expect("written");
    let file: std::fs::File = std::fs::File::options().write(true).open(&scratch.0).expect("opened");
    file.set_modified(SystemTime::now() - Duration::from_secs(3600)).expect("an old time");
    let path: &Path = &scratch.0;
    let before: usize = bytes_read();
    for (index, line) in source.lines().enumerate() {
        let Some(column) = line.find("node!(") else { continue };
        let tokens: &str = &line[column + "node!(".len()..line.len() - ");".len()];
        let naming: Naming = Naming::of_call(Some(path), index + 1, column + 1, tokens).expect("named");
        assert!(naming.named.is_some(), "{line}");
    }
    bytes_read() - before
}

#[test]
fn naming_each_site_reads_its_file_once_while_it_stays() {
    let (small, large): (usize, usize) = (read_by_calls(150), read_by_calls(300));
    assert_eq!((small, large), (module(150).len(), module(300).len()), "each call read the file again");
}
