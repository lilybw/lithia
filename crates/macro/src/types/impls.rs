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
    let values: TokenStream = values_of(view, &this, &path(ViewKind::Dto), fields, cfgs);
    // The values' view is plain data: its traits and methods beyond these are the user's (spec §4.3).
    let Some(host) = Host::of(&layout.host, view) else { return quote!(#shared #values) };
    let value: &Type = &layout.host_ty;
    // Each view of handles holds its host-node as `node`, by the handle it holds the host-node by, which tells what
    // its `node` offers: the set-only view's sets and names it, as a sub-graph's `setter()` view's does (spec §3.3).
    let handle: TokenStream = held(&layout.host, view, &value.to_token_stream());
    let nodes: TokenStream = nodes_path(view);
    let names: Vec<&Ident> = fields.iter().map(|field: &Field<'_>| &field.sub.name).collect();
    let labels: Vec<String> = names.iter().map(|name: &&Ident| name.unraw().to_string()).collect();
    let mut parts: Vec<TokenStream> = vec![quote!(handles #this, #nodes, #handle, #shown, [#(#names #labels),*])];
    if host.reads() {
        parts.push(quote!(reads #this, #value, [#(#names),*]));
        // A host-node of `()` is never `Display`, and an impl that never applies would still conflict with the
        // user's own (spec §4.3).
        if !matches!(value, Type::Tuple(unit) if unit.elems.is_empty()) {
            parts.push(quote!(display #this, #handle));
        }
    }
    if host.writes() {
        parts.push(quote!(writes #this, #value));
    }
    if host.node() || host == Host::Setter {
        parts.push(quote!(reflow #this));
    }
    if host.node() {
        parts.push(quote!(dispose #this));
    }
    if view == ViewKind::Own {
        let (accessor, setter): (TokenStream, TokenStream) = (path(ViewKind::Accessor), path(ViewKind::Setter));
        let (accessor_nodes, setter_nodes): (TokenStream, TokenStream) =
            (nodes_path(ViewKind::Accessor), nodes_path(ViewKind::Setter));
        parts.push(quote!(own #this, #accessor, #accessor_nodes, #setter, #setter_nodes, [#(#names),*]));
    }
    let subtles: TokenStream = subtles_of(fields, &this, cfgs);
    quote! {
        #shared
        #values
        #(#cfgs #lithia::__private::named_view! { #parts })*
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
        #lithia::__private::named_view! { shared #this, #shown, #full, [#(#labels),*], #own, #accessor, #setter, #dto }

        #cfgs
        impl #view_trait for #this {
            #(#members)*
        }
    }
}
