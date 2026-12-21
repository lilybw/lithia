// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What `node!` expands its options to: layers, and the comparator a node takes by default, which it probes once the
//! value type is known (spec §6.4, §7.6).

use std::any::TypeId;
use std::marker::PhantomData;

use crate::NodeValue;
use crate::access::sub_nodes::SubNodeSet;
use crate::api::options::{Equals, Options, Policies};

/// Applies a layer's settings to a creation's options (spec §7.6; the `__layer` option).
#[doc(hidden)]
pub fn layer<K>(options: Options<K>, apply: impl FnOnce(Options<K>) -> Options<K>) -> Options<K> {
    apply(options)
}

/// The masks `layer` gives a keyed node's options, which its lookup compares before the options are built; the layer
/// is called again for them, so it is `Fn` (spec §7.6, Access; §10.1, Keyed nodes).
#[doc(hidden)]
pub fn layer_reads<K>(shape: Policies, layer: &impl Fn(Options<K>) -> Options<K>) -> Option<Box<[SubNodeSet]>> {
    layer(Options::new(shape))
        .reads
        .map(|reads: smallvec::SmallVec<[SubNodeSet; 2]>| reads.into_vec().into_boxed_slice())
}

/// What `node!` probes, once the value type is known, for the comparator a node takes by default (spec §6.4).
#[doc(hidden)]
pub struct DefaultComparator<K>(pub(crate) PhantomData<fn() -> K>);

/// Chooses a node's default comparator once its value type is known; a pointer, so creation is not
/// compiled again per `node!` (spec §6.4).
pub(crate) type PickEquals<K> = fn(DefaultComparator<K>) -> Option<Equals<K>>;

/// A value type `node!` compares with `PartialEq` unless told otherwise (spec §6.4).
#[doc(hidden)]
pub trait EqualsByDefault: PartialEq + NodeValue {}

impl<T: PartialEq + NodeValue> EqualsByDefault for T {}

/// The default comparator of a type with `PartialEq`: `PartialEq`, except for `()` (spec §6.4).
#[doc(hidden)]
pub trait ImplicitViaEq<K> {
    /// The comparator, if any.
    fn __lithia_implicit(&self) -> Option<Equals<K>>;
}

impl<K: EqualsByDefault> ImplicitViaEq<K> for &DefaultComparator<K> {
    fn __lithia_implicit(&self) -> Option<Equals<K>> {
        // An effect's `()` is always equal to the last one, yet each run of it is a change.
        if TypeId::of::<K>() == TypeId::of::<()>() {
            return None;
        }
        Some(Equals::plain(|old: &K, new: &K| -> bool { old == new }))
    }
}

/// The default comparator of any other type: none, so every value propagates (spec §6.4).
#[doc(hidden)]
pub trait ImplicitViaNone<K> {
    /// No comparator.
    fn __lithia_implicit(&self) -> Option<Equals<K>>;
}

impl<K> ImplicitViaNone<K> for DefaultComparator<K> {
    fn __lithia_implicit(&self) -> Option<Equals<K>> {
        None
    }
}

/// No comparator by default: what `no_equals`, or an explicit `equals`, expands to (spec §6.4).
#[doc(hidden)]
pub fn no_implicit<K>(_: DefaultComparator<K>) -> Option<Equals<K>> {
    None
}
