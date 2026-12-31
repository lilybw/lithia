// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A derived node's body as `node!` writes it, a closure, made what its runs call: one that gives the run's last item,
//! or none. The body's kind says how: written async, returning a value, or returning a future (spec §3.1, §3.6, §8).

use std::future::{Future, IntoFuture};
use std::marker::PhantomData;
use std::sync::Arc;

use crate::NodeValue;
use crate::engine::graph::keyed::LoadExpression;
use crate::engine::graph::node::{AsyncFn, BodyCode, BoxFut};
use crate::engine::graph::parts::chroma;
use crate::expand::awaited::{ReturnsAwaited, ReturnsValue, hand_returned};
use crate::expand::emitting::{EndsWithItem, LastItem, ReturnedValueTarget, giving_last_item};
use crate::expand::outputs::OutputIndex;

/// Gives a body closure the kind `Fn`, as a constructor's bound would, and keeps its value's type open.
/// `let body = as_fn_body(move || 1u32);`
#[doc(hidden)]
#[inline(always)]
pub fn as_fn_body<B: Fn() -> R, R>(body: B) -> B {
    body
}

/// A derived node's body as its runs call it, of the chroma its node has.
#[doc(hidden)]
pub struct DerivedBody<K: NodeValue, Chroma> {
    pub(super) code: BodyCode<K>,
    chroma: PhantomData<Chroma>,
}

impl<K: NodeValue> DerivedBody<K, chroma::Sync> {
    /// The body whose call gives its run's last item, or none; `emits` where it emits itself or its node has outputs.
    fn called(call: impl Fn() -> Option<K> + Send + Sync + 'static, emits: bool) -> DerivedBody<K, chroma::Sync> {
        DerivedBody { code: BodyCode::Sync { call: Arc::new(call), emits }, chroma: PhantomData }
    }
}

impl<K: NodeValue> DerivedBody<K, chroma::Async> {
    /// The body whose future, awaited, ends its run as `end` says.
    fn awaited<B, F, E>(body: B, end: E, emits: bool) -> DerivedBody<K, chroma::Async>
    where
        B: Fn() -> F + Send + Sync + 'static,
        F: Future + Send + 'static,
        E: LastItem<F::Output, K>,
    {
        let future: AsyncFn<K> = Arc::new(move || -> BoxFut<Option<K>> { Box::pin(giving_last_item(body(), end)) });
        DerivedBody { code: BodyCode::Async { future, emits }, chroma: PhantomData }
    }
}

/// The kind of a body written async: its closure gives the future its runs poll.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct WrittenAsync;

impl WrittenAsync {
    /// `body`, whose output is its run's last item.
    #[inline]
    pub fn __lithia_body<B, F>(self, body: B, _out: OutputIndex<F::Output>) -> DerivedBody<F::Output, chroma::Async>
    where
        B: Fn() -> F + Send + Sync + 'static,
        F: Future<Output: NodeValue> + Send + 'static,
    {
        DerivedBody::awaited(body, EndsWithItem, false)
    }

    /// `body`, which emits, or whose node has outputs, and ends as `end` says.
    #[inline]
    pub fn __lithia_emitting_body<K, B, F, E>(
        self,
        body: B,
        end: E,
        _out: OutputIndex<K>,
    ) -> DerivedBody<K, chroma::Async>
    where
        K: NodeValue,
        B: Fn() -> F + Send + Sync + 'static,
        F: Future + Send + 'static,
        E: LastItem<F::Output, K>,
    {
        DerivedBody::awaited(body, end, true)
    }

    /// What the future `_body` gives gives, beside the type of its node's own value, `_out`.
    pub fn __lithia_target<B: FnOnce() -> F, F: Future, K>(
        self,
        _body: &B,
        _out: OutputIndex<K>,
    ) -> ReturnedValueTarget<F::Output, K> {
        ReturnedValueTarget::of()
    }
}

impl ReturnsValue {
    /// `body`, whose value is its run's last item.
    #[inline]
    pub fn __lithia_body<K, B>(self, body: B, _out: OutputIndex<K>) -> DerivedBody<K, chroma::Sync>
    where
        K: NodeValue,
        B: Fn() -> K + Send + Sync + 'static,
    {
        DerivedBody::called(move || Some(body()), false)
    }

    /// `body`, which emits, or whose node has outputs, and ends as `end` says.
    #[inline]
    pub fn __lithia_emitting_body<K, B, R, E>(
        self,
        body: B,
        end: E,
        _out: OutputIndex<K>,
    ) -> DerivedBody<K, chroma::Sync>
    where
        K: NodeValue,
        B: Fn() -> R + Send + Sync + 'static,
        E: LastItem<R, K>,
    {
        DerivedBody::called(move || end.last_item(body()), true)
    }
}

impl ReturnsAwaited {
    /// `body`, whose value is a future: an async body that awaits it, called in its run's first poll (spec §3.1, §8).
    #[inline]
    pub fn __lithia_body<B, F>(self, body: B, _out: OutputIndex<F::Output>) -> DerivedBody<F::Output, chroma::Async>
    where
        B: Fn() -> F + Send + Sync + 'static,
        F: IntoFuture<Output: NodeValue, IntoFuture: Send + 'static>,
    {
        let body: Arc<B> = Arc::new(body);
        DerivedBody::awaited(
            move || {
                let body: Arc<B> = Arc::clone(&body);
                async move { body().await }
            },
            EndsWithItem,
            false,
        )
    }

    /// `body`, which emits, or whose node has outputs, and hands the future it returns over (spec §3.6).
    #[inline]
    pub fn __lithia_emitting_body<K, B, F, E>(
        self,
        body: B,
        end: E,
        _out: OutputIndex<K>,
    ) -> DerivedBody<K, chroma::Sync>
    where
        K: NodeValue,
        B: Fn() -> F + Send + Sync + 'static,
        F: IntoFuture<IntoFuture: Send + 'static>,
        E: LastItem<F::Output, K>,
    {
        DerivedBody::called(move || hand_returned(body(), end, LoadExpression::default()), true)
    }
}
