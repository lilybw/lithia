// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a derived body's value makes of it when no `async` or `.await` says: a future is awaited by an async body,
//! any other value kept by a synchronous one (spec §3.1). The body's type decides, through the layered probes below.

use std::future::Future;
use std::marker::PhantomData;
use std::sync::Arc;

use crate::api::handle::{DerivedHandle, NodeHandle};
use crate::api::options::{KeyOption, Options};
use crate::expand::capture::Captured;
use crate::expand::create::{derived, derived_async};
use crate::expand::hosts::{derived_host, derived_host_async};
use crate::expand::options::PickDefaultComparator;
use crate::expand::outputs::OutputDecl;
use crate::{NodeValue, Site};

/// Gives a body closure the kind `Fn`, as a constructor's bound would, and keeps its value's type open.
/// `let body = as_fn_body(move || 1u32);`
#[doc(hidden)]
#[inline(always)]
pub fn as_fn_body<B: Fn() -> R, R>(body: B) -> B {
    body
}

/// A derived body, for the probes to read its value's type. `(&&DerivedBodyTarget(&body)).__lithia_body_kind()`
#[doc(hidden)]
pub struct DerivedBodyTarget<'a, B>(pub &'a B);

/// The kind of a body whose value is a future: an async body that awaits it.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct AwaitsReturnedFuture;

/// The kind of a body whose value is no future: a synchronous body that keeps it.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct KeepsReturnedValue;

/// First choice: a body whose value is a future.
#[doc(hidden)]
pub trait DerivedBodyViaFuture {
    fn __lithia_body_kind(&self) -> AwaitsReturnedFuture {
        AwaitsReturnedFuture
    }
}

impl<B, F> DerivedBodyViaFuture for &DerivedBodyTarget<'_, B>
where
    B: Fn() -> F,
    F: Future,
{
}

/// Last choice: any other body.
#[doc(hidden)]
pub trait DerivedBodyViaValue {
    fn __lithia_body_kind(&self) -> KeepsReturnedValue {
        KeepsReturnedValue
    }
}

impl<B> DerivedBodyViaValue for DerivedBodyTarget<'_, B> {}

/// A derived body beside the type `K` its field writes, which a value whose type is still open takes (spec §3.7).
/// `(&&&TypedDerivedBodyTarget(&body, PhantomData::<u32>)).__lithia_body_kind()`
#[doc(hidden)]
pub struct TypedDerivedBodyTarget<'a, B, K>(pub &'a B, pub PhantomData<K>);

/// First choice: a body whose value is `K`, or may be.
#[doc(hidden)]
pub trait TypedDerivedBodyViaValue {
    fn __lithia_body_kind(&self) -> KeepsReturnedValue {
        KeepsReturnedValue
    }
}

impl<B: Fn() -> K, K> TypedDerivedBodyViaValue for &&TypedDerivedBodyTarget<'_, B, K> {}

/// Second choice: a body whose value is a future of `K`.
#[doc(hidden)]
pub trait TypedDerivedBodyViaFuture {
    fn __lithia_body_kind(&self) -> AwaitsReturnedFuture {
        AwaitsReturnedFuture
    }
}

impl<B, F, K> TypedDerivedBodyViaFuture for &TypedDerivedBodyTarget<'_, B, K>
where
    B: Fn() -> F,
    F: Future<Output = K>,
{
}

/// Last choice: a body of another value, which the field's type then refuses.
#[doc(hidden)]
pub trait TypedDerivedBodyViaOther {
    fn __lithia_body_kind(&self) -> KeepsReturnedValue {
        KeepsReturnedValue
    }
}

impl<B, K> TypedDerivedBodyViaOther for TypedDerivedBodyTarget<'_, B, K> {}

impl KeepsReturnedValue {
    /// The derived node of a synchronous body, as `derived` makes it.
    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    pub fn __lithia_derived<K, B, Key>(
        self,
        site: &'static Site,
        deps: &[NodeHandle],
        captured: &Captured,
        init: K,
        body: B,
        options: Options<K, Key>,
        default_comparator: PickDefaultComparator<K>,
    ) -> DerivedHandle<K>
    where
        K: NodeValue,
        Key: KeyOption,
        B: Fn() -> K + Send + Sync + 'static,
    {
        derived(site, deps, captured, init, body, options, default_comparator)
    }

    /// The derived host-node of a synchronous body, whose outputs it emits on every path are never pending.
    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    pub fn __lithia_derived_host<K, B, O, Key>(
        self,
        site: &'static Site,
        deps: &[NodeHandle],
        captured: &Captured,
        init: K,
        body: B,
        options: Options<K, Key>,
        default_comparator: PickDefaultComparator<K>,
        outputs: O,
    ) -> DerivedHandle<K>
    where
        K: NodeValue,
        Key: KeyOption,
        B: Fn() -> K + Send + Sync + 'static,
        O: FnOnce(bool) -> Vec<OutputDecl>,
    {
        derived_host(site, deps, captured, init, body, options, default_comparator, move || outputs(true))
    }
}

impl AwaitsReturnedFuture {
    /// The derived node of an async body that awaits the future its body's value is.
    #[allow(clippy::too_many_arguments)]
    #[inline]
    pub fn __lithia_derived<K, B, F, Key>(
        self,
        site: &'static Site,
        deps: &[NodeHandle],
        captured: &Captured,
        init: K,
        body: B,
        options: Options<K, Key>,
        default_comparator: PickDefaultComparator<K>,
    ) -> DerivedHandle<K>
    where
        K: NodeValue,
        Key: KeyOption,
        B: Fn() -> F + Send + Sync + 'static,
        F: Future<Output = K> + Send + 'static,
    {
        // The body runs in the run's first poll, as an async body's code before its first `.await` does (spec §8).
        let body: Arc<B> = Arc::new(body);
        let run = move || {
            let body: Arc<B> = Arc::clone(&body);
            async move { body().await }
        };
        derived_async(site, deps, captured, init, run, options, default_comparator)
    }

    /// The derived host-node of such a body, whose outputs are pending until emitted, as an async body's are.
    #[allow(clippy::too_many_arguments)]
    #[inline]
    pub fn __lithia_derived_host<K, B, F, O, Key>(
        self,
        site: &'static Site,
        deps: &[NodeHandle],
        captured: &Captured,
        init: K,
        body: B,
        options: Options<K, Key>,
        default_comparator: PickDefaultComparator<K>,
        outputs: O,
    ) -> DerivedHandle<K>
    where
        K: NodeValue,
        Key: KeyOption,
        B: Fn() -> F + Send + Sync + 'static,
        F: Future<Output = K> + Send + 'static,
        O: FnOnce(bool) -> Vec<OutputDecl>,
    {
        let body: Arc<B> = Arc::new(body);
        let run = move || {
            let body: Arc<B> = Arc::clone(&body);
            async move { body().await }
        };
        derived_host_async(site, deps, captured, init, run, options, default_comparator, move || outputs(false))
    }
}
