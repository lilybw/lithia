// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The impls every named type's views share, which `types!()` writes as one call of this macro per part, so its
//! output holds the structs, the trait and these calls, not the impls written out (spec §4.3).

/// The impls of one part of a named type's view, by `types!()`, one arm per part. Not part of the public API.
#[doc(hidden)]
#[macro_export]
macro_rules! __lithia_named_view {
    // `shared` is for every view; `handles`, `reads`, `display`, `writes`, `reflow` and `dispose` for a view of
    // handles, as its host-node's handle has them; `own` for the type itself.
    // Its name, node path and subtles, and its link to the other views (spec §4.3).
    (shared $this:ty, $name:expr, $path:expr, [$($label:expr),*], $own:ty, $accessor:ty, $setter:ty, $dto:ty) => {
        impl $crate::SubGraphType for $this {
            const NAME: &'static str = $name;
            const PATH: &'static str = $path;
            const SUBTLE_NAMES: &'static [&'static str] = &[$($label),*];
        }

        impl $crate::Views for $this {
            type Own = $own;
            type Accessor = $accessor;
            type Setter = $setter;
            type Dto = $dto;
        }
    };
    // Its nodes by `Deref`, `Clone`, `Debug` by name and ids, and the hidden traits every handle has.
    // Paths a struct literal names are given as identifiers, which it takes where a `path` fragment it would not.
    (handles $this:ty, $($nodes:ident)::+, $handle:ty, $name:expr, [$($field:ident $label:literal),*]) => {
        impl ::core::ops::Deref for $this {
            type Target = $($nodes)::+;

            fn deref(&self) -> &$($nodes)::+ {
                &self.__lithia_nodes
            }
        }

        #[allow(dead_code)]
        impl $this {
            /// The view of `nodes`, which only `node!` and these impls build.
            fn __lithia_of(nodes: $($nodes)::+) -> Self {
                Self { __lithia_nodes: nodes }
            }
        }

        impl ::core::clone::Clone for $this {
            fn clone(&self) -> Self {
                Self::__lithia_of($($nodes)::+ {
                    node: $crate::NodeOf::__lithia_new(::core::clone::Clone::clone(
                        $crate::NodeOf::__lithia_inner(&self.node),
                    )),
                    $($field: ::core::clone::Clone::clone(&self.$field),)*
                })
            }
        }

        // Its name, and its host-node's id and each subtle's, never a value.
        impl ::core::fmt::Debug for $this {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.debug_struct($name)
                    .field("node", &$crate::__private::Identified::__lithia_node_id($crate::NodeOf::__lithia_inner(&self.node)))
                    $(.field($label, &$crate::__private::Identified::__lithia_node_id(&self.$field)))*
                    .finish()
            }
        }

        impl $crate::__private::Sealed for $this {}

        #[diagnostic::do_not_recommend]
        impl $crate::__private::HasHandle for $this {
            type Handle = Self;

            fn __lithia_owned(self) -> Self {
                self
            }
        }

        impl $crate::__private::TraceableOrigin for $this {
            type Inner = $handle;
        }

        impl $crate::__private::Identified for $this {
            fn __lithia_node_id(&self) -> $crate::__private::NodeId {
                $crate::__private::Identified::__lithia_node_id($crate::NodeOf::__lithia_inner(&self.node))
            }

            fn __lithia_held_stamp(&self) -> $crate::__private::HeldStamp {
                $crate::__private::Identified::__lithia_held_stamp($crate::NodeOf::__lithia_inner(&self.node))
                    $(.max($crate::__private::Identified::__lithia_held_stamp(&self.$field)))*
            }
        }
    };
    // `Readable`, its host-node's value and its sub-nodes moved with it, and what a body's expansion calls.
    (reads $this:ty, $value:ty, [$($field:ident),*]) => {
        impl $crate::Readable for $this {
            type Value = $value;

            #[track_caller]
            fn get(&self) -> $crate::Ref<$value> {
                $crate::Readable::get($crate::NodeOf::__lithia_inner(&self.node))
            }

            fn try_get(&self) -> ::core::result::Result<$crate::Ref<$value>, $crate::DisposedError> {
                $crate::Readable::try_get($crate::NodeOf::__lithia_inner(&self.node))
            }

            fn changes(&self) -> $crate::Changes<$value> {
                $crate::Readable::changes($crate::NodeOf::__lithia_inner(&self.node))
            }

            fn __lithia_node(&self) -> $crate::__private::NodeHandle {
                $crate::Readable::__lithia_node($crate::NodeOf::__lithia_inner(&self.node))
            }

            fn __lithia_each_node(&self, each: &mut dyn ::core::ops::FnMut($crate::__private::NodeHandle)) {
                $crate::Readable::__lithia_each_node($crate::NodeOf::__lithia_inner(&self.node), each);
                $($crate::Readable::__lithia_each_node(&self.$field, each);)*
            }

            fn __lithia_move_dep(&self, read_only: bool) {
                $crate::Readable::__lithia_move_dep($crate::NodeOf::__lithia_inner(&self.node), read_only);
                $($crate::Readable::__lithia_move_dep(&self.$field, read_only);)*
            }
        }

        #[allow(dead_code)]
        impl $this {
            /// Clones the sub-graph for a body, recorded as a capture its body only reads.
            #[doc(hidden)]
            pub fn __lithia_capture_ro(&self) -> Self {
                $crate::__private::read_only_clone(self)
            }

            /// Flags the handles a `move` body is about to take as internal.
            #[doc(hidden)]
            pub fn __lithia_move(&self) {
                $crate::Readable::__lithia_move_dep(self, false);
            }

            /// Like `__lithia_move`, recorded as a capture its body only reads.
            #[doc(hidden)]
            pub fn __lithia_move_ro(&self) {
                $crate::Readable::__lithia_move_dep(self, true);
            }

            /// A field path whose value is this sub-graph.
            #[doc(hidden)]
            pub fn __lithia_is_handle(&self) -> bool {
                true
            }

            /// Records the host-node and its sub-nodes as ones a body reaching them by a field path may write.
            #[doc(hidden)]
            pub fn __lithia_field(&self) {
                $crate::__private::field_of($crate::NodeOf::__lithia_inner(&self.node));
                $($crate::__private::field_of(&self.$field);)*
            }
        }
    };
    // `Display` where the host-node's handle is: the bound binds a lifetime, so it is left to each use, and a value
    // that is not `Display` leaves the impl out rather than fail where it is written.
    (display $this:ty, $handle:ty) => {
        /// Formats the host-node's value as its handle does.
        impl ::core::fmt::Display for $this
        where
            for<'__lithia> $handle: ::core::fmt::Display,
        {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                ::core::fmt::Display::fmt($crate::NodeOf::__lithia_inner(&self.node), f)
            }
        }
    };
    // `Writable`, for a view that writes its host-node.
    (writes $this:ty, $value:ty) => {
        impl $crate::Writable for $this {
            type Value = $value;

            #[track_caller]
            fn set(&self, value: $value) {
                $crate::Writable::set($crate::NodeOf::__lithia_inner(&self.node), value);
            }

            #[track_caller]
            fn try_set(&self, value: $value) -> ::core::result::Result<(), $crate::SetError<$value>> {
                $crate::Writable::try_set($crate::NodeOf::__lithia_inner(&self.node), value)
            }

            #[track_caller]
            fn load(
                &self,
                future: impl ::core::future::IntoFuture<
                    Output = $value,
                    IntoFuture: ::core::marker::Send + 'static,
                >,
            ) {
                $crate::Writable::load($crate::NodeOf::__lithia_inner(&self.node), future);
            }

            #[track_caller]
            fn try_load(
                &self,
                future: impl ::core::future::IntoFuture<
                    Output = $value,
                    IntoFuture: ::core::marker::Send + 'static,
                >,
            ) -> ::core::result::Result<(), $crate::DisposedError> {
                $crate::Writable::try_load($crate::NodeOf::__lithia_inner(&self.node), future)
            }
        }
    };
    // `Reflow`, for a view that holds its host-node's own handle or sets it.
    (reflow $this:ty) => {
        impl $crate::Reflow for $this {
            fn __lithia_reflow_node(&self) -> $crate::__private::NodeHandle {
                $crate::Reflow::__lithia_reflow_node($crate::NodeOf::__lithia_inner(&self.node))
            }
        }
    };
    // `Dispose`, for a view that holds its host-node's own handle.
    (dispose $this:ty) => {
        impl $crate::Dispose for $this {
            fn __lithia_dispose_node(&self) -> $crate::__private::NodeHandle {
                $crate::Dispose::__lithia_dispose_node($crate::NodeOf::__lithia_inner(&self.node))
            }
        }
    };
    // The type itself: `accessor()` and `setter()`, the hidden link a sub-graph holding it reads, and the views'
    // conversions from a reference to it.
    (
        own $this:ty, $accessor:ty, $($accessor_nodes:ident)::+, $setter:ty, $($setter_nodes:ident)::+,
        [$($field:ident),*]
    ) => {
        #[allow(dead_code)]
        impl $this {
            /// The sub-graph read-only: each node as its `Accessor`, nested sub-graphs alike.
            #[must_use = "an accessor dropped at once anchors and lets go of its nodes for nothing"]
            pub fn accessor(&self) -> $accessor {
                <$accessor>::__lithia_of($($accessor_nodes)::+ {
                        node: $crate::NodeOf::__lithia_new($crate::__private::HandleViews::accessor_view(
                            $crate::NodeOf::__lithia_inner(&self.node),
                        )),
                    $($field: $crate::__private::HandleViews::accessor_view(&self.$field),)*
                })
            }

            /// The sub-graph set-only: each source node as its `Setter`, any other an `Unsettable`.
            #[must_use = "a setter dropped at once anchors and lets go of its nodes for nothing"]
            pub fn setter(&self) -> $setter {
                <$setter>::__lithia_of($($setter_nodes)::+ {
                        node: $crate::NodeOf::__lithia_new($crate::__private::HandleViews::setter_view(
                            $crate::NodeOf::__lithia_inner(&self.node),
                        )),
                    $($field: $crate::__private::HandleViews::setter_view(&self.$field),)*
                })
            }
        }

        impl $crate::__private::HandleViews for $this {
            type Accessor = $accessor;
            type Setter = $setter;

            fn accessor_view(&self) -> $accessor {
                self.accessor()
            }

            fn setter_view(&self) -> $setter {
                self.setter()
            }
        }

        /// The read-only view, as `accessor()` makes it.
        impl ::core::convert::From<&$this> for $accessor {
            fn from(own: &$this) -> $accessor {
                own.accessor()
            }
        }

        /// The set-only view, as `setter()` makes it.
        impl ::core::convert::From<&$this> for $setter {
            fn from(own: &$this) -> $setter {
                own.setter()
            }
        }
    };
}

/// linbo's `Subtles` of a named type's view of handles, by `types!()`: each `pub` subtle shown by its label, a node's
/// by its handle and role, a sub-graph's by its own `Subtles`. Only with `linbo-access`; else nothing (spec §4.3).
#[cfg(feature = "linbo-access")]
#[doc(hidden)]
#[macro_export]
macro_rules! __lithia_linbo_subtles {
    ($this:ty; $($kind:ident $field:ident $label:literal $role:ident;)*) => {
        impl $crate::__private::linbo::Subtles for $this {
            fn visit_subtles_at<__V: $crate::__private::linbo::SubtleVisitor>(
                &self,
                __lithia_path: &mut ::std::vec::Vec<&'static str>,
                __lithia_visitor: &mut __V,
            ) {
                $(
                    __lithia_path.push($label);
                    $crate::__lithia_linbo_subtles!(@$kind &self.$field, __lithia_path, $role, __lithia_visitor);
                    __lithia_path.pop();
                )*
            }
        }
    };
    (@node $value:expr, $path:ident, $role:ident, $visitor:ident) => {
        $crate::__private::linbo::SubtleHandle::visit_handle(
            $value,
            $path,
            $crate::__private::linbo::SubtleRole::$role,
            $visitor,
        )
    };
    (@graph $value:expr, $path:ident, $role:ident, $visitor:ident) => {
        $crate::__private::linbo::Subtles::visit_subtles_at($value, $path, $visitor)
    };
}

/// linbo's `Subtles` of a named type's view of handles: nothing, as lithia is built without `linbo-access`.
#[cfg(not(feature = "linbo-access"))]
#[doc(hidden)]
#[macro_export]
macro_rules! __lithia_linbo_subtles {
    ($($tokens:tt)*) => {};
}
