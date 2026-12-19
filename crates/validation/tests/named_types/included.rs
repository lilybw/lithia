// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Sites in files the library `include!`s, one of the crate's and two its build script writes: they take their
//! names and node paths from the file, below the including module's path, and the including module's `types!()`
//! defines the named ones, unless the file calls its own.

use lithia::{Generated, SourceNode};
use lithia_validation::{generated, generated_own, included};

/// `Generated`'s name and node path of a type, through a bound.
fn named<G: Generated>(_: &G) -> (&'static str, &'static str) {
    (G::NAME, G::PATH)
}

#[lithia::test]
async fn an_included_files_sites_are_named_from_the_file_and_typed_by_the_includer() {
    let shown: included::Shown = included::shown();
    let inner: &included::shown::Inner = &shown.inner;
    lithia::flush().await;
    assert_eq!((*shown.a.get(), *inner.b.get()), (1, 2));
    assert_eq!(named(&shown), ("Shown", "lithia_validation::included::shown@shown"));
    assert_eq!(named(inner), ("shown::Inner", "lithia_validation::included::shown@shown.inner"));
    assert_eq!(included::unnamed(), ("UnnamedMade", "lithia_validation::included::unnamed@made"));
}

#[lithia::test]
async fn a_build_scripts_files_sites_are_typed_by_the_module_that_includes_them() {
    let made: generated::Made = generated::made();
    let level: generated::Level = generated::level();
    let held: &SourceNode<u8> = &level;
    lithia::flush().await;
    assert_eq!((*made.a.get(), *held.get()), (1, 2));
    assert_eq!(named(&made), ("Made", "lithia_validation::generated::made@made"));
    assert_eq!(generated::unnamed(), ("UnnamedMade", "lithia_validation::generated::unnamed@made"));
    let own: generated_own::Own = generated_own::own();
    let inner: &generated_own::own::Inner = &own.inner;
    lithia::flush().await;
    assert_eq!((*own.a.get(), *inner.b.get()), (1, 2));
    assert_eq!(named(&own), ("Own", "lithia_validation::generated_own::own@own"));
}
