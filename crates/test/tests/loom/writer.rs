// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A writer waiting in `flush` runs what its write readies (spec §11.4, step 4).

use super::*;

/// The writer runs its chain itself and finds its scope settled when it is done.
#[test]
fn a_writer_runs_its_own_chain() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (a, c): (SourceNode<i32>, DerivedNode<i32>) = scope.batch(|| {
            let a: SourceNode<i32> = node!(1);
            let b: DerivedNode<i32> = node!(|a| *a.get() + 1);
            let c: DerivedNode<i32> = node!(|b| *b.get() * 10);
            (a, c)
        });
        scope.flush();
        scope.flush_batch(|| a.set(2));
        assert_eq!(*c.get(), 30);
        assert!(model::quiet(&a));
    });
}

/// The writer's run of a node races a worker's run of it for an earlier write of the same scope:
/// one run at a time, and the node ends on the last write (spec §7.3, §11.4 step 5).
#[test]
fn a_writer_runs_beside_a_worker() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (a, doubled): (SourceNode<i32>, DerivedNode<i32>) = scope.batch(|| {
                let a: SourceNode<i32> = node!(1);
                let doubled: DerivedNode<i32> = node!(|a| *a.get() * 2);
                (a, doubled)
            });
            scope.flush();
            scope.batch(|| a.set(2));
            scope.flush_batch(|| a.set(3));
            assert_eq!(*doubled.get(), 6);
            assert!(model::quiet(&a));
        });
    });
}

/// The writer keeps both siblings its write readies, across its yield, while a worker runs them for
/// an earlier write of the same scope: one run of each at a time, each ending on the last write
/// (spec §7.3, §11.4 step 4).
#[test]
fn a_writer_keeps_both_siblings_beside_a_worker() {
    check(|| {
        with_worker(|| {
            let scope: ModelScope = ModelScope::new();
            let (a, left, right): (SourceNode<i32>, DerivedNode<i32>, DerivedNode<i32>) = scope.batch(|| {
                let a: SourceNode<i32> = node!(1);
                let left: DerivedNode<i32> = node!(|a| *a.get() + 1);
                let right: DerivedNode<i32> = node!(|a| *a.get() * 10);
                (a, left, right)
            });
            scope.flush();
            scope.batch(|| a.set(2));
            scope.flush_batch(|| a.set(3));
            assert_eq!((*left.get(), *right.get()), (4, 30));
            assert!(model::quiet(&a));
        });
    });
}

/// Two writers in two scopes each write one input of a join and run what that readies: each
/// settles, and once both have, the join matches its inputs (spec §8).
#[test]
fn two_writers_run_one_join() {
    check(|| {
        let scope: ModelScope = ModelScope::new();
        let (a, b, sum): (SourceNode<i32>, SourceNode<i32>, DerivedNode<i32>) = scope.batch(|| {
            let a: SourceNode<i32> = node!(0);
            let b: SourceNode<i32> = node!(0);
            let sum: DerivedNode<i32> = node!(|a, b| *a.get() + *b.get());
            (a, b, sum)
        });
        scope.flush();
        let other: loom::thread::JoinHandle<()> = {
            let b: SourceNode<i32> = b.clone();
            loom::thread::spawn(move || {
                let scope: ModelScope = ModelScope::new();
                scope.flush_batch(|| b.set(20));
            })
        };
        scope.flush_batch(|| a.set(1));
        other.join().unwrap();
        scope.flush();
        while !model::quiet(&sum) {
            if !model::run_one() {
                loom::thread::yield_now();
            }
        }
        assert_eq!(*sum.get(), 21);
    });
}
