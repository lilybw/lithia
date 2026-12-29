// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Option values for `node!`: each option's constants live in a module of its name (spec §3.2).

use crate::access::sub_nodes::{SubNode, SubNodeSet};
use std::marker::PhantomData;
use std::sync::Arc;

use crate::NodeValue;
use crate::engine::graph::keyed::CapturedComparisonInputs;
use crate::engine::graph::parts::{KeyAndCapturedInputs, NotKeyed, OptionalPart};
use crate::expand::keyed::{GivenKey, KeyArg, KeyedLookupOutcome};
use crate::expand::options::{DefaultComparator, PickDefaultComparator};

/// Defines an option's module: its opaque policy type, the constants that are its only values, and
/// a `Debug` that prints the constant's path.
macro_rules! policy {
    (
        $(#[$module_doc:meta])*
        mod $module:ident;
        $(#[$type_doc:meta])*
        struct $name:ident($inner:ident) default $default:ident;
        $($(#[$const_doc:meta])* const $constant:ident = $variant:ident;)+
    ) => {
        $(#[$module_doc])*
        pub mod $module {
            $(#[$type_doc])*
            #[derive(Clone, Copy, PartialEq, Eq, Hash)]
            pub struct $name(pub(crate) $inner);

            #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
            pub(crate) enum $inner {
                $($variant,)+
            }

            $($(#[$const_doc])* pub const $constant: $name = $name($inner::$variant);)+

            impl Default for $name {
                fn default() -> Self {
                    $default
                }
            }

            impl std::fmt::Debug for $name {
                fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    let name: &str = match self.0 {
                        $($inner::$variant => concat!(stringify!($module), "::", stringify!($constant)),)+
                    };
                    f.write_str(name)
                }
            }
        }
    };
}

policy! {
    /// Values of the `batches` option: whether a derived node runs on partly propagated batches
    /// ([spec §7.2]). `node!(|a, b| a.get() + b.get(), { batches: WHOLE })`
    ///
    /// [spec §7.2]: https://lilybw.com/lithia/spec/#72-scheduling
    mod batches;
    /// When a derived node runs while batches are still reaching it; one of the constants beside it.
    struct Batches(Runs) default PARTIAL;
    /// Runs once every batch that has reached the node is ready at it, never on one batch's changes
    /// beside another's half-propagated ones.
    const WHOLE = OnWhole;
    /// Runs as soon as a batch is ready at the node, whatever other batches are on their way. The default.
    const PARTIAL = OnPartial;
}

policy! {
    /// Values of the `resilience` option: whether failed parents fail a node, or a failed host-node an output of it
    /// ([spec §9.2]).
    /// `node!(|a, b| a.get() + b.get(), { resilience: NONE })`
    ///
    /// [spec §9.2]: https://lilybw.com/lithia/spec/#92-resilience
    mod resilience;
    /// How many failures of what feeds it a node withstands; one of the constants beside it.
    struct Resilience(Fails) default COMPLETE;
    /// Never fails through its parents, nor an output through its host-node. The default.
    const COMPLETE = Never;
    /// Fails once all of its parents are failed; an output, which has one host-node, as with `NONE`.
    const PARTIAL = WhenAll;
    /// Fails once any parent is failed, and an output once its host-node is.
    const NONE = WhenAny;
}

policy! {
    /// Values of the `disposed` option: what readers and children see once a node is disposed
    /// ([spec §10.5](https://lilybw.com/lithia/spec/#105-ghosts)). `node!(0, { disposed: MASK })`
    mod disposed;
    /// What a disposed node shows; one of the constants beside it.
    struct Disposed(Ghost) default FAIL;
    /// `get` panics and children see a failed parent; the value drops once the last child has run on it. The default.
    const FAIL = Fail;
    /// `get` returns the last value, and children see a ready parent, frozen.
    const MASK = Mask;
    /// `get` returns the last value, and children see a parent pending forever.
    const PEND = Pend;
}

/// Comparator for the `equals` option, where `true` means equal.
#[doc(hidden)]
pub struct Equals<K>(Compare<K>);

/// A comparator closure, shared by a node and its comparisons.
type Closure<K> = Arc<dyn Fn(&K, &K) -> bool + Send + Sync>;

/// A comparator: `PartialEq` through a plain function, a closure that may own data, or the diff of a
/// node with sub-nodes, which names the sub-nodes that differ (spec §7.6).
enum Compare<K> {
    Plain(fn(&K, &K) -> bool),
    /// The closure, and whether dropping it may run user code.
    Shared(Closure<K>, bool),
    SubNodes(crate::access::lita::Diff<K>),
}

impl<K> Clone for Equals<K> {
    fn clone(&self) -> Self {
        Equals(match &self.0 {
            Compare::Plain(f) => Compare::Plain(*f),
            Compare::Shared(f, glue) => Compare::Shared(Arc::clone(f), *glue),
            Compare::SubNodes(f) => Compare::SubNodes(*f),
        })
    }
}

impl<K: 'static> Equals<K> {
    /// A comparator from a plain function, which costs nothing to keep or drop.
    pub(crate) fn plain(compare: fn(&K, &K) -> bool) -> Self {
        Equals(Compare::Plain(compare))
    }

    /// A comparator from a closure.
    pub(crate) fn shared<F: Fn(&K, &K) -> bool + Send + Sync + 'static>(compare: F) -> Self {
        Equals(Compare::Shared(Arc::new(compare), std::mem::needs_drop::<F>()))
    }

    /// A node's sub-node diff as its comparator: values are equal when no sub-node differs (spec §7.6).
    pub(crate) fn sub_nodes(diff: crate::access::lita::Diff<K>) -> Self {
        Equals(Compare::SubNodes(diff))
    }

    /// Whether `new` differs from `old`, and the parts in which it does: none for a node without parts, and
    /// `None` if equal, as a diff naming no part is (spec §7.6).
    pub(crate) fn differs(&self, old: &K, new: &K) -> Option<SubNodeSet> {
        let differ = |equal: bool| -> Option<SubNodeSet> { (!equal).then_some(SubNodeSet::EMPTY) };
        match &self.0 {
            Compare::Plain(f) => differ(f(old, new)),
            Compare::Shared(f, _) => differ(f(old, new)),
            Compare::SubNodes(f) => Some(f(old, new)).filter(|parts: &SubNodeSet| !parts.is_empty()),
        }
    }

    /// Whether dropping the comparator may run user code, so it drops off the protocol.
    pub(crate) fn owns_data(&self) -> bool {
        matches!(self.0, Compare::Shared(_, true))
    }

    /// Whether it is a closure, which another creation at the same site may bring anew with other captures.
    pub(crate) fn is_closure(&self) -> bool {
        matches!(self.0, Compare::Shared(..))
    }

    /// Drops the comparator: off the protocol if dropping it may run user code, here otherwise (spec §10.3).
    pub(crate) fn release(self, runtime: Option<&tokio::runtime::Handle>) {
        if let Compare::Shared(_, true) = self.0 {
            crate::engine::lifetime::drops::drop_later(self, runtime);
        }
    }
}

/// The options that shape how a node behaves: part of a keyed node's identity (spec §10.1).
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Policies {
    pub(crate) batches: batches::Batches,
    pub(crate) resilience: resilience::Resilience,
    pub(crate) disposed: disposed::Disposed,
}

impl Policies {
    /// Starts from the defaults.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the `batches` option.
    pub fn batches(mut self, batches: batches::Batches) -> Self {
        self.batches = batches;
        self
    }

    /// Sets the `resilience` option.
    pub fn resilience(mut self, resilience: resilience::Resilience) -> Self {
        self.resilience = resilience;
        self
    }

    /// Sets the `disposed` option.
    pub fn disposed(mut self, disposed: disposed::Disposed) -> Self {
        self.disposed = disposed;
        self
    }

    /// Whether the node runs on whole batches only.
    pub(crate) fn whole_batches(&self) -> bool {
        self.batches == batches::WHOLE
    }

    /// Whether, once disposed, the node fails its readers and children and drops its value.
    pub(crate) fn ghost_fails(&self) -> bool {
        self.disposed == disposed::FAIL
    }
}

/// Options of one node, as resolved by `node!`; `Key` says by its type whether the `key` option was given.
#[doc(hidden)]
pub struct Options<K, Key = NoKey> {
    pub(crate) equals: Option<Equals<K>>,
    pub(crate) shape: Policies,
    /// The key and what the lookup by it found, if the `key` option was given (spec §4.7).
    pub(crate) keyed: Key,
    /// The node's count of parts; its comparator tells them apart (spec §7.6).
    pub(crate) parts: Option<u8>,
    /// The sub-nodes read of each dependency, in the order the dependencies are given, each an edge (spec §7.6).
    pub(crate) reads: Option<Vec<Vec<SubNode>>>,
}

/// Options without the `key` option.
#[doc(hidden)]
pub struct NoKey;

/// Options with the `key` option: the key, and what the lookup by it found (spec §4.7).
#[doc(hidden)]
pub struct KeyGiven(pub(crate) GivenKey);

/// Whether a node's options give the `key` option, as a type: the record's `KeyAndCapturedInputs` part or `NotKeyed` (spec §4.7, §5).
/// `fn create<K, Key: KeyOption>(options: Options<K, Key>)`
#[doc(hidden)]
pub trait KeyOption: Send + 'static {
    /// The record's key part: `KeyAndCapturedInputs` with a key, `NotKeyed` without.
    type RecordPart: OptionalPart<KeyAndCapturedInputs> + Sync;
    /// The key and what the lookup by it found, if given.
    fn into_given(self) -> Option<KeyGiven>;
    /// The same, in place.
    fn given(&mut self) -> Option<&mut KeyGiven>;
}

impl KeyOption for NoKey {
    type RecordPart = NotKeyed;

    #[inline]
    fn into_given(self) -> Option<KeyGiven> {
        None
    }

    #[inline]
    fn given(&mut self) -> Option<&mut KeyGiven> {
        None
    }
}

impl KeyOption for KeyGiven {
    type RecordPart = KeyAndCapturedInputs;

    #[inline]
    fn into_given(self) -> Option<KeyGiven> {
        Some(self)
    }

    #[inline]
    fn given(&mut self) -> Option<&mut KeyGiven> {
        Some(self)
    }
}

impl<K> Options<K> {
    /// Starts from `shape`, with no comparator and no key.
    pub fn new(shape: Policies) -> Self {
        Options { equals: None, shape, keyed: NoKey, parts: None, reads: None }
    }

    /// Sets the key, with what the lookup by key found and the captures to keep (spec §4.7).
    pub fn keyed<T>(
        self,
        reclaim: KeyedLookupOutcome<K>,
        key: KeyArg<T>,
        inputs: CapturedComparisonInputs,
    ) -> Options<K, KeyGiven>
    where
        K: NodeValue,
    {
        let Options { equals, shape, keyed: NoKey, parts, reads }: Options<K> = self;
        Options { equals, shape, keyed: KeyGiven(GivenKey::new(reclaim, key, inputs)), parts, reads }
    }
}

impl<K, Key> Options<K, Key> {
    /// Gives the node `count` parts, told apart by `diff` (spec §7.6; `access::lita::sub_nodes`).
    pub(crate) fn parts(mut self, count: u8, diff: crate::access::lita::Diff<K>) -> Self
    where
        K: 'static,
    {
        assert!(count <= SubNode::PARTS, "lithia: a node has at most SubNode::PARTS parts");
        self.parts = Some(count);
        self.equals = Some(Equals::sub_nodes(diff));
        self
    }

    /// Reads the sub-nodes `reads[i]` names of the `i`-th dependency (spec §7.6; `access::lita::reads`).
    pub(crate) fn reads(mut self, reads: &[&[SubNode]]) -> Self {
        self.reads = Some(reads.iter().map(|read: &&[SubNode]| read.to_vec()).collect());
        self
    }

    /// Sets the comparator; `true` means equal.
    pub fn equals(mut self, equals: impl Fn(&K, &K) -> bool + Send + Sync + 'static) -> Self
    where
        K: 'static,
    {
        self.equals = Some(Equals::shared(equals));
        self
    }

    /// Takes the comparator `pick` chooses by type when no `equals` was given (spec §6.4).
    pub(crate) fn or_implicit(mut self, pick: PickDefaultComparator<K>) -> Self {
        let default_comparator: Option<Equals<K>> = pick(DefaultComparator(PhantomData));
        if self.equals.is_none() {
            self.equals = default_comparator;
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expand::options::ImplicitViaEq;

    #[test]
    fn the_default_comparator_is_a_plain_function() {
        // A closure would cost every node an allocation, and every freed node a deferred drop.
        let picked: Option<Equals<u64>> = (&&DefaultComparator::<u64>(PhantomData)).__lithia_implicit();
        assert!(matches!(picked, Some(Equals(Compare::Plain(_)))));
        assert!(picked.is_some_and(|eq: Equals<u64>| eq.differs(&1, &1).is_none() && eq.differs(&1, &2).is_some()));
    }

    #[test]
    fn only_a_closure_that_owns_data_drops_off_the_protocol() {
        let plain: Equals<u64> = Equals::shared(|a: &u64, b: &u64| a == b);
        assert!(matches!(plain.0, Compare::Shared(_, false)));
        let owned: Vec<u64> = vec![1];
        let owning: Equals<u64> = Equals::shared(move |a: &u64, b: &u64| owned.contains(a) && a == b);
        assert!(matches!(owning.0, Compare::Shared(_, true)));
        assert!(!plain.owns_data() && owning.owns_data());
        assert!(!Equals::<u64>::sub_nodes(|_: &u64, _: &u64| crate::access::sub_nodes::SubNodeSet::EMPTY).owns_data());
    }
}
