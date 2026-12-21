// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The impls of a named type's views: their links to each other, their trait, and the operations of the handle
//! each holds its host-node by (spec §3.3, §4.3).

use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::ext::IdentExt;
use syn::{Ident, Type, Visibility};

use lithia_ecosystem::ViewKind;
use lithia_parsing::layout::{Layout, Role};
use lithia_parsing::names::nested_name;

use super::Context;
use super::define::{Field, Held, held, types_path};

/// The handle a view holds its host-node by, which decides what the view offers (spec §3.3).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Host {
    Source,
    Derived,
    Accessor,
    Setter,
    Unsettable,
}

impl Host {
    /// The handle `view` holds a host-node of `role` by; `None` in the values' view, which holds no handle.
    fn of(role: &Role, view: ViewKind) -> Option<Host> {
        let derived: bool = matches!(role, Role::Derived);
        match view {
            ViewKind::Own if derived => Some(Host::Derived),
            ViewKind::Own => Some(Host::Source),
            ViewKind::Accessor => Some(Host::Accessor),
            ViewKind::Setter if derived => Some(Host::Unsettable),
            ViewKind::Setter => Some(Host::Setter),
            ViewKind::Dto => None,
        }
    }

    /// Whether it reads, and so is `Readable` and `Display` where its value is.
    fn reads(self) -> bool {
        matches!(self, Host::Source | Host::Derived | Host::Accessor)
    }

    /// Whether it writes, and so is `Writable`.
    fn writes(self) -> bool {
        matches!(self, Host::Source | Host::Setter)
    }

    /// Whether it is a node's own handle, which `Dispose` takes.
    fn node(self) -> bool {
        matches!(self, Host::Source | Host::Derived)
    }
}

/// The hook a crate of lithia's ecosystem reads a view of handles `this` by: each `pub` subtle shown to a visitor
/// by its path, role and handle, a nested or named sub-graph's under its field's name (spec §4.3).
fn subtles_of(fields: &[Field<'_>], this: &TokenStream, cfgs: &TokenStream) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let visits: Vec<TokenStream> = fields
        .iter()
        .filter(|field: &&Field<'_>| matches!(field.sub.vis, Visibility::Public(_)))
        .map(|Field { sub, outside, .. }: &Field<'_>| {
            let (name, label): (&Ident, String) = (&sub.name, sub.name.unraw().to_string());
            let visit: TokenStream = match outside {
                Held::Node(role, _) => {
                    let role: TokenStream = match role {
                        Role::Derived => quote!(Derived),
                        Role::Accessor => quote!(Accessor),
                        _ => quote!(Source),
                    };
                    quote! {
                        #lithia::__private::SubtleHandle::visit_handle(
                            &self.#name,
                            __lithia_path,
                            #lithia::__private::SubtleRole::#role,
                            __lithia_visitor,
                        )
                    }
                }
                Held::Nested(_) | Held::Named(_) => quote! {
                    #lithia::__private::Subtles::visit_subtles_at(&self.#name, __lithia_path, __lithia_visitor)
                },
            };
            quote! {
                __lithia_path.push(#label);
                #visit;
                __lithia_path.pop();
            }
        })
        .collect();
    quote! {
        #cfgs
        impl #lithia::__private::Subtles for #this {
            fn visit_subtles_at<__V: #lithia::__private::SubtleVisitor>(
                &self,
                __lithia_path: &mut ::std::vec::Vec<&'static str>,
                __lithia_visitor: &mut __V,
            ) {
                #(#visits)*
            }
        }
    }
}

/// The impls of a named type's `view`, `path` naming each view's struct and `nodes_path` the struct of nodes a view
/// of handles derefs to: its link to the others, its `view_trait`, and for a view of handles the operations of its
/// host-node's handle (spec §4.3).
#[allow(clippy::too_many_arguments)]
pub(super) fn impls_of(
    layout: &Layout,
    view: ViewKind,
    path: &dyn Fn(ViewKind) -> TokenStream,
    nodes_path: &dyn Fn(ViewKind) -> TokenStream,
    view_trait: &TokenStream,
    shown: &str,
    node_path: &str,
    fields: &[Field<'_>],
    context: &Context<'_>,
) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let Context { cfgs, .. }: &Context<'_> = context;
    let this: TokenStream = path(view);
    let shared: TokenStream = shared(view, &this, path, view_trait, shown, node_path, fields, cfgs);
    // The values' view is plain data: its traits and methods beyond these are the user's (spec §4.3).
    let Some(host) = Host::of(&layout.host, view) else { return shared };
    let value: &Type = &layout.host_ty;
    let handles: Handles<'_> = Handles {
        view,
        host,
        handle: held(&layout.host, view, &value.to_token_stream()),
        nodes: nodes_path(view),
        nodes_of: (nodes_path(ViewKind::Accessor), nodes_path(ViewKind::Setter)),
        // Each view of handles holds its host-node as `node`, by the handle it holds the host-node by, which tells
        // what its `node` offers: the set-only view's sets and names it, as a sub-graph's `setter()` view's does
        // (spec §3.3).
        host_ref: quote!(#lithia::NodeOf::__lithia_inner(&self.node)),
        this,
        value,
        names: fields.iter().map(|field: &Field<'_>| &field.sub.name).collect(),
        shown,
        cfgs,
    };
    let subtles: TokenStream = subtles_of(fields, &handles.this, cfgs);
    let (handle_impls, display, inherent): (TokenStream, TokenStream, TokenStream) = (
        handles.clone_and_debug(),
        handles.display(),
        handles.inherent(&path(ViewKind::Accessor), &path(ViewKind::Setter)),
    );
    let (sealed, has_node, readable, writable): (TokenStream, TokenStream, TokenStream, TokenStream) =
        (handles.owned(), handles.has_node(), handles.readable(), handles.writable());
    let (reflow, dispose, id, view_impl): (TokenStream, TokenStream, TokenStream, TokenStream) = (
        handles.reflow(),
        handles.dispose(),
        handles.id(),
        handles.view_impl(&path(ViewKind::Accessor), &path(ViewKind::Setter)),
    );
    let deref: TokenStream = handles.deref();
    let values: TokenStream = values_of(view, &handles.this, &path(ViewKind::Dto), fields, cfgs);
    quote! {
        #values
        #shared
        #deref
        #handle_impls
        #display
        #inherent
        #sealed
        #has_node
        #readable
        #writable
        #reflow
        #dispose
        #id
        #view_impl
        #subtles
    }
}

/// `values()` of a view that reads, its `pub` sub-nodes' values cloned into `dto` where each is `Clone`, or
/// `set_values()` of the set-only view, which writes its `pub` source sub-nodes from one in one batch (spec §4.3).
fn values_of(
    view: ViewKind,
    this: &TokenStream,
    dto: &TokenStream,
    fields: &[Field<'_>],
    cfgs: &TokenStream,
) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let types: TokenStream = types_path();
    let public: Vec<&Field<'_>> =
        fields.iter().filter(|field: &&Field<'_>| matches!(field.sub.vis, Visibility::Public(_))).collect();
    if view == ViewKind::Setter {
        let writes: Vec<TokenStream> = public
            .iter()
            .map(|Field { sub, outside, .. }: &&Field<'_>| {
                let name: &Ident = &sub.name;
                match outside {
                    Held::Node(Role::Derived | Role::Accessor, _) => quote!(let _ = values.#name;),
                    Held::Node(..) => quote!(#lithia::Writable::set(&self.#name, values.#name);),
                    Held::Nested(_) | Held::Named(_) => {
                        quote!(#lithia::__private::SetValues::__lithia_set_values(&self.#name, values.#name);)
                    }
                }
            })
            .collect();
        return quote! {
            #cfgs
            impl #lithia::__private::SetValues for #this {
                fn __lithia_set_values(&self, values: #dto) {
                    #(#writes)*
                }
            }

            #cfgs
            #[allow(dead_code)]
            impl #this {
                /// Writes each `pub` source sub-node's value from `values` in one batch; the others' are left out.
                pub fn set_values(&self, values: #dto) {
                    #lithia::__private::one_batch(|| #lithia::__private::SetValues::__lithia_set_values(self, values));
                }
            }
        };
    }
    if view == ViewKind::Dto {
        return TokenStream::new();
    }
    // Each bound binds a lifetime, so one that fails leaves `values()` out, rather than fail where it is written.
    let (mut bounds, mut reads): (Vec<TokenStream>, Vec<TokenStream>) = (Vec::new(), Vec::new());
    for Field { sub, outside, .. } in public {
        let name: &Ident = &sub.name;
        match outside {
            Held::Node(_, value) => {
                bounds.push(quote!(for<'__lithia> #value: ::core::clone::Clone));
                reads.push(quote!(#name: ::core::clone::Clone::clone(&*#lithia::Readable::get(&self.#name))));
            }
            Held::Nested(_) | Held::Named(_) => {
                let held: TokenStream = outside.ty(view, &types, false);
                bounds.push(quote!(for<'__lithia> #held: #lithia::__private::Values));
                reads.push(quote!(#name: #lithia::__private::Values::__lithia_values(&self.#name)));
            }
        }
    }
    quote! {
        #cfgs
        impl #lithia::__private::Values for #this
        where
            #(#bounds,)*
        {
            fn __lithia_values(&self) -> #dto {
                #dto { #(#reads,)* }
            }
        }

        #cfgs
        #[allow(dead_code)]
        impl #this {
            /// Each `pub` sub-node's value, cloned, where every one is `Clone`.
            pub fn values(&self) -> #dto
            where
                for<'__lithia> #this: #lithia::__private::Values,
            {
                #lithia::__private::Values::__lithia_values(self)
            }
        }
    }
}

/// What every view of a named type has, its values' view too: its name and node path, its link to the other views,
/// and its `view_trait`, each `pub` sub-node as the view holds it (spec §4.3).
#[allow(clippy::too_many_arguments)]
fn shared(
    view: ViewKind,
    this: &TokenStream,
    path: &dyn Fn(ViewKind) -> TokenStream,
    view_trait: &TokenStream,
    shown: &str,
    node_path: &str,
    fields: &[Field<'_>],
    cfgs: &TokenStream,
) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let full: TokenStream = crate::node::full_path(node_path);
    // The values' view names only the sub-nodes it holds: the `pub` ones (spec §4.3).
    let labels: Vec<String> = fields
        .iter()
        .filter(|field: &&Field<'_>| view != ViewKind::Dto || matches!(field.sub.vis, Visibility::Public(_)))
        .map(|field: &Field<'_>| field.sub.name.unraw().to_string())
        .collect();
    let (own, accessor, setter, dto): (TokenStream, TokenStream, TokenStream, TokenStream) =
        (path(ViewKind::Own), path(ViewKind::Accessor), path(ViewKind::Setter), path(ViewKind::Dto));
    let types: TokenStream = types_path();
    let members: Vec<TokenStream> = fields
        .iter()
        .filter(|field: &&Field<'_>| matches!(field.sub.vis, Visibility::Public(_)))
        .filter_map(|Field { sub, outside, .. }: &Field<'_>| {
            let (assoc, getter): (Ident, &Ident) = (nested_name(&sub.name).ok()?, &sub.name);
            let ty: TokenStream = outside.ty(view, &types, false);
            Some(quote! {
                type #assoc = #ty;
                fn #getter(&self) -> &#ty {
                    &self.#getter
                }
            })
        })
        .collect();
    quote! {
        #cfgs
        impl #lithia::SubGraphType for #this {
            const NAME: &'static str = #shown;
            const PATH: &'static str = #full;
            const SUBTLE_NAMES: &'static [&'static str] = &[#(#labels),*];
        }

        #cfgs
        impl #lithia::Views for #this {
            type Own = #own;
            type Accessor = #accessor;
            type Setter = #setter;
            type Dto = #dto;
        }

        #cfgs
        impl #view_trait for #this {
            #(#members)*
        }
    }
}

/// A view of handles, whose impls are its host-node handle's operations as `host` offers them (spec §3.3, §4.3).
struct Handles<'a> {
    view: ViewKind,
    host: Host,
    /// The view's struct, as the impls name it.
    this: TokenStream,
    /// The handle it holds its host-node by, of the host-node's value.
    handle: TokenStream,
    /// The struct of nodes it derefs to.
    nodes: TokenStream,
    /// The structs of nodes of the read-only and set-only views.
    nodes_of: (TokenStream, TokenStream),
    /// That handle, reached from `self`.
    host_ref: TokenStream,
    /// The host-node's own type.
    value: &'a Type,
    /// Its sub-nodes' fields.
    names: Vec<&'a Ident>,
    /// The type's name, as its `NAME` shows it.
    shown: &'a str,
    cfgs: &'a TokenStream,
}

impl Handles<'_> {
    /// `Deref` to the struct of its nodes, which is how its `node` and sub-nodes are read, and never assigned
    /// (spec §4.3).
    fn deref(&self) -> TokenStream {
        let Handles { this, nodes, cfgs, .. }: &Handles<'_> = self;
        quote! {
            #cfgs
            impl ::core::ops::Deref for #this {
                type Target = #nodes;

                fn deref(&self) -> &#nodes {
                    &self.__lithia_nodes
                }
            }
        }
    }

    /// `Clone` and `Debug`, which a view of handles is as every handle is (spec §4.3).
    fn clone_and_debug(&self) -> TokenStream {
        let lithia: TokenStream = crate::krate::lithia();
        let Handles { this, nodes, host_ref, names, shown, cfgs, .. }: &Handles<'_> = self;
        let labels: Vec<String> = names.iter().map(|name: &&Ident| name.unraw().to_string()).collect();
        quote! {
            #cfgs
            impl ::core::clone::Clone for #this {
                fn clone(&self) -> Self {
                    Self {
                        __lithia_nodes: #nodes {
                            node: #lithia::NodeOf::__lithia_new(::core::clone::Clone::clone(#host_ref)),
                            #(#names: ::core::clone::Clone::clone(&self.#names),)*
                        },
                    }
                }
            }

            // Its name, and its host-node's id and each subtle's, never a value (spec §4.3).
            #cfgs
            impl ::core::fmt::Debug for #this {
                fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                    f.debug_struct(#shown)
                        .field("node", &#lithia::__private::HandleId::__lithia_node_id(#host_ref))
                        #(.field(#labels, &#lithia::__private::HandleId::__lithia_node_id(&self.#names)))*
                        .finish()
                }
            }
        }
    }

    /// `Display` where the host-node's value is, for a view that reads (spec §4.3).
    fn display(&self) -> TokenStream {
        let Handles { host, this, handle, host_ref, value, cfgs, .. }: &Handles<'_> = self;
        // A host-node of `()` is never `Display`, and an impl that never applies would still conflict with the user's
        // own (spec §4.3). A bound of a type without parameters holds or fails where it is written, unless it binds a
        // lifetime, which leaves it to each use as a parameter's would be: so the impl is missing where the host-node's
        // value is not `Display`, rather than an error.
        if !host.reads() || matches!(value, Type::Tuple(unit) if unit.elems.is_empty()) {
            return TokenStream::new();
        }
        quote! {
            /// Formats the host-node's value as its handle does.
            #cfgs
            impl ::core::fmt::Display for #this
            where
                for<'__lithia> #handle: ::core::fmt::Display,
            {
                fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                    ::core::fmt::Display::fmt(#host_ref, f)
                }
            }
        }
    }

    /// The view's own methods: about all its nodes, and those a body's expansion calls; everything about its
    /// host-node is its `node`'s, so the set-only view has none (spec §3.3, §4.3).
    fn inherent(&self, accessor: &TokenStream, setter: &TokenStream) -> TokenStream {
        let Handles { this, cfgs, .. }: &Handles<'_> = self;
        let (reads, views): (TokenStream, TokenStream) = (self.captured(), self.views(accessor, setter));
        if reads.is_empty() && views.is_empty() {
            return TokenStream::new();
        }
        quote! {
            #cfgs
            #[allow(dead_code)]
            impl #this {
                #reads
                #views
            }
        }
    }

    /// What a view that reads offers of its host-node is its `node`'s, which lithia gives every `NodeOf` of a
    /// handle that reads; the view keeps only what a body's expansion calls (spec §3.7, §4.3).
    fn captured(&self) -> TokenStream {
        let lithia: TokenStream = crate::krate::lithia();
        let Handles { host, host_ref, names, .. }: &Handles<'_> = self;
        if !host.reads() {
            return TokenStream::new();
        }
        quote! {
            /// Clones the sub-graph for a body, recorded as a capture its body only reads.
            #[doc(hidden)]
            pub fn __lithia_capture_ro(&self) -> Self {
                #lithia::__private::read_only_clone(self)
            }

            /// Flags the handles a `move` body is about to take as internal.
            #[doc(hidden)]
            pub fn __lithia_move(&self) {
                #lithia::Readable::__lithia_move_dep(self, false);
            }

            /// Like `__lithia_move`, recorded as a capture its body only reads.
            #[doc(hidden)]
            pub fn __lithia_move_ro(&self) {
                #lithia::Readable::__lithia_move_dep(self, true);
            }

            /// A field path whose value is this sub-graph.
            #[doc(hidden)]
            pub fn __lithia_is_handle(&self) -> bool {
                true
            }

            /// Records the host-node and its sub-nodes as ones a body reaching them by a field path may write.
            #[doc(hidden)]
            pub fn __lithia_field(&self) {
                #lithia::__private::field_of(#host_ref);
                #(#lithia::__private::field_of(&self.#names);)*
            }
        }
    }

    /// The type's own view's `accessor()` and `setter()`, the other two views of handles (spec §3.3).
    fn views(&self, accessor: &TokenStream, setter: &TokenStream) -> TokenStream {
        let lithia: TokenStream = crate::krate::lithia();
        let Handles { view, host_ref, names, nodes_of: (accessor_nodes, setter_nodes), .. }: &Handles<'_> = self;
        if *view != ViewKind::Own {
            return TokenStream::new();
        }
        quote! {
            /// The sub-graph read-only: each node as its `Accessor`, nested sub-graphs alike.
            #[must_use = "an accessor dropped at once anchors and lets go of its nodes for nothing"]
            pub fn accessor(&self) -> #accessor {
                #accessor {
                    __lithia_nodes: #accessor_nodes {
                        node: #lithia::NodeOf::__lithia_new(#lithia::__private::HandleViews::accessor_view(#host_ref)),
                        #(#names: #lithia::__private::HandleViews::accessor_view(&self.#names),)*
                    },
                }
            }

            /// The sub-graph set-only: each source node as its `Setter`, any other an `Unsettable`.
            #[must_use = "a setter dropped at once anchors and lets go of its nodes for nothing"]
            pub fn setter(&self) -> #setter {
                #setter {
                    __lithia_nodes: #setter_nodes {
                        node: #lithia::NodeOf::__lithia_new(#lithia::__private::HandleViews::setter_view(#host_ref)),
                        #(#names: #lithia::__private::HandleViews::setter_view(&self.#names),)*
                    },
                }
            }
        }
    }

    /// The sealed traits every handle has, by which lithia takes it as one it owns.
    fn owned(&self) -> TokenStream {
        let lithia: TokenStream = crate::krate::lithia();
        let Handles { this, cfgs, .. }: &Handles<'_> = self;
        quote! {
            #cfgs
            impl #lithia::__private::Sealed for #this {}

            #cfgs
            #[diagnostic::do_not_recommend]
            impl #lithia::__private::OwnedHandle for #this {
                type Handle = Self;

                fn __lithia_owned(self) -> Self {
                    self
                }
            }
        }
    }

    /// The handle the view holds its host-node by, which its `node`, a `NodeOf`, holds (spec §3.3).
    fn has_node(&self) -> TokenStream {
        let lithia: TokenStream = crate::krate::lithia();
        let Handles { this, handle, cfgs, .. }: &Handles<'_> = self;
        quote! {
            #cfgs
            impl #lithia::__private::HasNode for #this {
                type Inner = #handle;
            }
        }
    }

    /// `Readable`, for a view that reads: its host-node's value, and its sub-nodes moved with it.
    fn readable(&self) -> TokenStream {
        let lithia: TokenStream = crate::krate::lithia();
        let Handles { host, this, host_ref, value, names, cfgs, .. }: &Handles<'_> = self;
        if !host.reads() {
            return TokenStream::new();
        }
        quote! {
            #cfgs
            impl #lithia::Readable for #this {
                type Value = #value;

                #[track_caller]
                fn get(&self) -> #lithia::Ref<#value> {
                    #lithia::Readable::get(#host_ref)
                }

                fn try_get(&self) -> ::core::result::Result<#lithia::Ref<#value>, #lithia::Ghosted> {
                    #lithia::Readable::try_get(#host_ref)
                }

                fn changes(&self) -> #lithia::Changes<#value> {
                    #lithia::Readable::changes(#host_ref)
                }

                fn __lithia_node(&self) -> #lithia::__private::NodeHandle {
                    #lithia::Readable::__lithia_node(#host_ref)
                }

                fn __lithia_move_dep(&self, read_only: bool) {
                    #lithia::Readable::__lithia_move_dep(#host_ref, read_only);
                    #(#lithia::Readable::__lithia_move_dep(&self.#names, read_only);)*
                }
            }
        }
    }

    /// `Writable`, for a view that writes its host-node.
    fn writable(&self) -> TokenStream {
        let lithia: TokenStream = crate::krate::lithia();
        let Handles { host, this, host_ref, value, cfgs, .. }: &Handles<'_> = self;
        if !host.writes() {
            return TokenStream::new();
        }
        quote! {
            #cfgs
            impl #lithia::Writable for #this {
                type Value = #value;

                #[track_caller]
                fn set(&self, value: #value) {
                    #lithia::Writable::set(#host_ref, value);
                }

                #[track_caller]
                fn try_set(&self, value: #value) -> ::core::result::Result<(), #lithia::Rejected<#value>> {
                    #lithia::Writable::try_set(#host_ref, value)
                }
            }
        }
    }

    /// `Reflow`, for a view that holds its host-node's own handle or sets it.
    fn reflow(&self) -> TokenStream {
        let lithia: TokenStream = crate::krate::lithia();
        let Handles { host, this, host_ref, cfgs, .. }: &Handles<'_> = self;
        if !host.node() && *host != Host::Setter {
            return TokenStream::new();
        }
        quote! {
            #cfgs
            impl #lithia::Reflow for #this {
                fn __lithia_reflow_node(&self) -> #lithia::__private::NodeHandle {
                    #lithia::Reflow::__lithia_reflow_node(#host_ref)
                }
            }
        }
    }

    /// `Dispose`, for a view that holds its host-node's own handle.
    fn dispose(&self) -> TokenStream {
        let lithia: TokenStream = crate::krate::lithia();
        let Handles { host, this, host_ref, cfgs, .. }: &Handles<'_> = self;
        if !host.node() {
            return TokenStream::new();
        }
        quote! {
            #cfgs
            impl #lithia::Dispose for #this {
                fn __lithia_dispose_node(&self) -> #lithia::__private::NodeHandle {
                    #lithia::Dispose::__lithia_dispose_node(#host_ref)
                }
            }
        }
    }

    /// The id of its host-node, which every view names, an `Unsettable` too, though it holds no handle of it
    /// (spec §5.1).
    fn id(&self) -> TokenStream {
        let lithia: TokenStream = crate::krate::lithia();
        let Handles { this, host_ref, cfgs, .. }: &Handles<'_> = self;
        quote! {
            #cfgs
            impl #lithia::__private::HandleId for #this {
                fn __lithia_node_id(&self) -> #lithia::__private::NodeId {
                    #lithia::__private::HandleId::__lithia_node_id(#host_ref)
                }
            }
        }
    }

    /// The hidden link from the type's own view to its other views of handles, which a sub-graph holding it reads, and
    /// the conversions to them.
    fn view_impl(&self, accessor: &TokenStream, setter: &TokenStream) -> TokenStream {
        let lithia: TokenStream = crate::krate::lithia();
        let Handles { view, this, cfgs, .. }: &Handles<'_> = self;
        if *view != ViewKind::Own {
            return TokenStream::new();
        }
        quote! {
            #cfgs
            impl #lithia::__private::HandleViews for #this {
                type Accessor = #accessor;
                type Setter = #setter;

                fn accessor_view(&self) -> Self::Accessor {
                    self.accessor()
                }

                fn setter_view(&self) -> Self::Setter {
                    self.setter()
                }
            }

            /// The read-only view, as `accessor()` makes it.
            #cfgs
            impl ::core::convert::From<&#this> for #accessor {
                fn from(own: &#this) -> #accessor {
                    own.accessor()
                }
            }

            /// The set-only view, as `setter()` makes it.
            #cfgs
            impl ::core::convert::From<&#this> for #setter {
                fn from(own: &#this) -> #setter {
                    own.setter()
                }
            }
        }
    }
}
