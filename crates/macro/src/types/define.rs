// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The items of a named type: its views' structs, its trait and the module of its nested types, and a named leaf's
//! aliases (spec §4.3).

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, quote};
use syn::ext::IdentExt;
use syn::visit::Visit;
use syn::visit_mut::{self, VisitMut};
use syn::{Ident, Type, Visibility};

use lithia_ecosystem::ViewKind;
use lithia_parsing::layout::{Layout, Role, SubNodeSpec};
use lithia_parsing::names::{
    NODES_SUFFIX, TRAIT_SUFFIX, TYPES_MODULE, VIEWS, hidden_name, module_name, nested_name, suffixed, type_ident,
    view_name,
};
use lithia_parsing::site::{Inferred, InferredHandle, Site};

use super::impls::impls_of;
use super::refusals::{Mentions, coinciding, unnameable};
use super::{Context, Defined, cfgs_of, error};

/// The aliases a named leaf's `let` names, `pub type Bar = ::lithia::SourceHandle<u32>;` and its views', `BarAccessor`,
/// `BarSetter` and `BarDto`, defined in the types' module; errors go to `out`, and its names to `defined` (spec §4.3).
pub(super) fn leaf(
    site: &Site,
    place: &str,
    vis: &Visibility,
    defined: &mut Vec<Defined>,
    out: &mut TokenStream,
) -> Option<TokenStream> {
    let name: String = site.name();
    let found: Option<&Inferred> = site.inferred.iter().find(|leaf: &&Inferred| leaf.path.is_empty());
    let ty: Option<Type> =
        found.and_then(|leaf: &Inferred| leaf.ty.as_deref()).and_then(|ty: &str| syn::parse_str::<Type>(ty).ok());
    let names: Vec<Defined> = VIEWS
        .into_iter()
        .map(|view: ViewKind| Defined {
            name: view_name(&name, view),
            cfgs: site.cfgs.clone(),
            what: format!("{} the node at {place}", view_what(view)),
        })
        .collect();
    let mut mentions: Mentions = Mentions(Vec::new());
    if let Some(ty) = &ty {
        mentions.visit_type(ty);
    }
    let mut refusals: Vec<String> = unnameable(site, &mentions, &name, place);
    refusals.extend(coinciding(&names, defined));
    if !refusals.is_empty() {
        refusals.iter().for_each(|message: &String| out.extend(error(Span::call_site(), message)));
        return None;
    }
    defined.extend(names);
    let ident: Ident = type_ident(&name, Span::call_site());
    // A type the file does not say is the stand-in, which the leaf's `node!` reports at its value.
    let value: TokenStream = untyped(ty.map(rebased).as_ref());
    let held: FieldHeldType = match found.map(|leaf: &Inferred| &leaf.handle) {
        Some(InferredHandle::Named(graph)) => FieldHeldType::Named(syn::parse_str(graph).ok()?),
        Some(InferredHandle::Derived) => FieldHeldType::Node(Role::Derived, value),
        Some(InferredHandle::Accessor) => FieldHeldType::Node(Role::Accessor, value),
        Some(InferredHandle::Source) | None => FieldHeldType::Node(Role::Source, value),
    };
    let cfgs: TokenStream = cfgs_of(site);
    let vis: TokenStream = rebased_vis_by(vis, 1);
    let aliases: Vec<TokenStream> = VIEWS
        .into_iter()
        .map(|view: ViewKind| {
            let alias: Ident = suffixed(&ident, view.suffix());
            let doc: String = match view {
                ViewKind::Own => format!(
                    "A named node's handle, as its `node!` makes it; `{ident}Accessor` and `{ident}Setter` are its \
                     views, and `{ident}Dto` its value."
                ),
                ViewKind::Accessor => format!("The read-only view of `{ident}`, as `accessor()` gives it."),
                ViewKind::Setter => format!("The set-only view of `{ident}`, as `setter()` gives it."),
                ViewKind::Dto => format!("The value of `{ident}`, its node's type."),
            };
            let handle: TokenStream = held.ty(view, &TokenStream::new(), true);
            quote! {
                #[doc = #doc]
                #cfgs
                #[allow(dead_code)]
                #vis type #alias = #handle;
            }
        })
        .collect();
    Some(quote!(#(#aliases)*))
}

/// What `view` is of a named type, for a message: "the type of", "the read-only view of".
pub(super) fn view_what(view: ViewKind) -> &'static str {
    match view {
        ViewKind::Own => "the type of",
        ViewKind::Accessor => "the read-only view of",
        ViewKind::Setter => "the set-only view of",
        ViewKind::Dto => "the values of",
    }
}

/// Whether a layout holds a nested sub-graph, whose type goes in a module of its own.
pub(super) fn has_graphs(layout: &Layout) -> bool {
    layout.subs.iter().any(|sub: &SubNodeSpec| sub.nested.is_some())
}

/// `super::super::…`, `depth` times.
fn supers(depth: usize) -> TokenStream {
    let supers: Vec<TokenStream> = (0..depth).map(|_: usize| quote!(super)).collect();
    quote!(#(#supers)::*)
}

/// What a sub-node of `role` holding `value` is in `view`: its handle in a view of handles, its value in the values'
/// view (spec §3.3). A nested sub-graph, `Role::Graph`, without a layout of its own is held as a source node.
pub(super) fn held(role: &Role, view: ViewKind, value: &TokenStream) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    match (view, role) {
        (ViewKind::Dto, _) => value.clone(),
        (ViewKind::Own, Role::Derived) => quote!(#lithia::DerivedHandle<#value>),
        (ViewKind::Own, Role::Accessor) | (ViewKind::Accessor, _) => quote!(#lithia::Accessor<#value>),
        (ViewKind::Own, _) => quote!(#lithia::SourceHandle<#value>),
        (ViewKind::Setter, Role::Derived | Role::Accessor) => quote!(#lithia::Unsettable<#value>),
        (ViewKind::Setter, _) => quote!(#lithia::Setter<#value>),
    }
}

/// A named sub-graph's type in a view, or its trait, by its path and `suffix`: `types` before one of this module's,
/// and another module's written one module up `inside` the types' module.
fn named_path(path: &syn::Path, suffix: &str, types: &TokenStream, inside: bool) -> TokenStream {
    let mut path: syn::Path = path.clone();
    if let Some(last) = path.segments.last_mut() {
        last.ident = suffixed(&last.ident, suffix);
    }
    if path.segments.len() == 1 {
        return quote!(#types #path);
    }
    if inside {
        Rebase.visit_path_mut(&mut path);
    }
    quote!(#path)
}

/// What a sub-node of a named type is, which decides what each view holds of it.
pub(super) enum FieldHeldType {
    /// A nested sub-graph, by its hidden name.
    Nested(Ident),
    /// Another site's named sub-graph, by its path from the site's module.
    Named(syn::Path),
    /// A node, by its role, and its value's type as spelled where it is used.
    Node(Role, TokenStream),
}

impl FieldHeldType {
    /// What `view` holds of it, `types` being the types' module's path, spelled `inside` that module or not.
    pub(super) fn ty(&self, view: ViewKind, types: &TokenStream, inside: bool) -> TokenStream {
        match self {
            FieldHeldType::Nested(hidden) => {
                let ident: Ident = suffixed(hidden, view.suffix());
                quote!(#types #ident)
            }
            FieldHeldType::Named(path) => named_path(path, view.suffix(), types, inside),
            FieldHeldType::Node(role, value) => held(role, view, value),
        }
    }

    /// The trait a view's type of it implements, for a sub-graph, as the types' module spells it.
    fn bound(&self) -> Option<TokenStream> {
        match self {
            FieldHeldType::Nested(hidden) => {
                let ident: Ident = suffixed(hidden, TRAIT_SUFFIX);
                Some(quote!(#ident))
            }
            FieldHeldType::Named(path) => Some(named_path(path, TRAIT_SUFFIX, &TokenStream::new(), true)),
            FieldHeldType::Node(..) => None,
        }
    }
}

/// One sub-node of a named type: how it is written, and what it is as the types' module and the site's module spell it.
pub(super) struct Field<'a> {
    pub(super) sub: &'a SubNodeSpec,
    pub(super) inside: FieldHeldType,
    pub(super) outside: FieldHeldType,
}

/// The path to the types' module from the module `types!()` stands in, `self::lithia_types::`.
pub(super) fn types_path() -> TokenStream {
    let module: Ident = Ident::new(TYPES_MODULE, Span::call_site());
    quote!(self::#module::)
}

/// Rewrites a path written in the module `types!()` stands in for the types' module inside it: `self::x` is
/// `super::x` there, and `super::x` is `super::super::x`.
struct Rebase;

impl VisitMut for Rebase {
    fn visit_path_mut(&mut self, path: &mut syn::Path) {
        if path.leading_colon.is_none()
            && let Some(first) = path.segments.first_mut()
        {
            if first.ident == "self" {
                first.ident = Ident::new("super", first.ident.span());
            } else if first.ident == "super" {
                let up: syn::PathSegment = syn::PathSegment::from(Ident::new("super", first.ident.span()));
                path.segments.insert(0, up);
            }
        }
        visit_mut::visit_path_mut(self, path);
    }
}

/// A type written in the module `types!()` stands in, as the types' module inside it spells it.
pub(super) fn rebased(mut ty: Type) -> Type {
    Rebase.visit_type_mut(&mut ty);
    ty
}

/// A visibility written in the module `types!()` stands in, as the types' module inside it spells it, so a field
/// is visible where it was written to be: private is `pub(super)`, `pub(super)` is `pub(in super::super)`.
pub(super) fn rebased_vis(vis: &Visibility) -> TokenStream {
    rebased_vis_by(vis, 1)
}

/// A visibility written in the module `types!()` stands in, as a module `levels` below it spells it: `pub(self)`
/// two below is `pub(in super::super)`; `pub`, `pub(crate)` and `pub(in crate::…)` are the same at every depth.
pub(super) fn rebased_vis_by(vis: &Visibility, levels: usize) -> TokenStream {
    let mut path: syn::Path = match vis {
        Visibility::Public(_) => return quote!(pub),
        Visibility::Inherited => syn::parse_quote!(self),
        Visibility::Restricted(restricted) => (*restricted.path).clone(),
    };
    if path.segments.first().is_some_and(|first: &syn::PathSegment| first.ident == "crate") {
        return vis.to_token_stream();
    }
    for _ in 0..levels {
        Rebase.visit_path_mut(&mut path);
    }
    match matches!(vis, Visibility::Inherited) && path.is_ident("super") {
        true => quote!(pub(super)),
        false => quote!(pub(in #path)),
    }
}

/// One named type: its struct's identifier at the site's module, the names from the site's type to it,
/// `Pos` then `Size`, as its `NAME` shows it, `pos::Size`, and how many modules below the site's it is reached.
pub(super) struct NamedTypePosition<'a> {
    pub(super) ident: &'a Ident,
    pub(super) chain: Vec<String>,
    pub(super) shown: String,
    pub(super) depth: usize,
}

/// Defines `tree`'s type, views and trait, and those nested in it under hidden names, in `items`, their impls in
/// `impls`; returns the module that re-exports the nested ones, `pub mod pos { pub use … as Size; }`.
pub(super) fn define(
    layout: &Layout,
    tree: &NamedTypePosition<'_>,
    node_path: &str,
    context: &Context<'_>,
    items: &mut TokenStream,
    impls: &mut TokenStream,
) -> TokenStream {
    // Each item stands at the visibility `types!(…)` gives.
    let lithia: TokenStream = crate::krate::lithia();
    let Context { cfgs, attributes, .. }: &Context<'_> = context;
    let NamedTypePosition { ident, chain, shown, depth }: &NamedTypePosition<'_> = tree;
    // The structs and traits stand in the types' module, a nested type's module's items one module further each.
    let (vis, inner_vis): (TokenStream, TokenStream) =
        (rebased_vis_by(attributes.vis(), 1), rebased_vis_by(attributes.vis(), depth + 2));
    let last: &String = chain.last().unwrap_or(&chain[0]);
    let module: Ident = module_name(last);
    let up: TokenStream = supers(depth + 1);
    let (here, types): (TokenStream, TokenStream) = (TokenStream::new(), types_path());
    let mut reexports: Vec<TokenStream> = Vec::new();
    let mut fields: Vec<Field<'_>> = Vec::new();
    for sub in &layout.subs {
        let inner: Option<(&Layout, Ident)> = sub.nested.as_ref().zip(nested_name(&sub.name).ok());
        let (inside, outside): (FieldHeldType, FieldHeldType) = match inner {
            Some((inner, nested)) => {
                let mut inner_chain: Vec<String> = chain.clone();
                inner_chain.push(nested.to_string());
                let inner_ident: Ident = hidden_name(&inner_chain);
                let inner_shown: String = match shown.rsplit_once("::") {
                    Some((outer, _)) => format!("{outer}::{module}::{nested}"),
                    None => format!("{module}::{nested}"),
                };
                let inner_path: String = format!("{node_path}.{}", sub.name.unraw());
                let inner_tree: NamedTypePosition<'_> =
                    NamedTypePosition { ident: &inner_ident, chain: inner_chain, shown: inner_shown, depth: depth + 1 };
                let inner_module: TokenStream = define(inner, &inner_tree, &inner_path, context, items, impls);
                // A nested type, its views and its trait are named in its module by re-exports (spec §4.3).
                for suffix in VIEWS.map(ViewKind::suffix).into_iter().chain([TRAIT_SUFFIX]) {
                    let (hidden, named): (Ident, Ident) = (suffixed(&inner_ident, suffix), suffixed(&nested, suffix));
                    reexports.push(quote!(#[doc(inline)] #inner_vis use #up::#hidden as #named;));
                }
                // The structs of nodes its views of handles deref to, which its `node!` fills by these names.
                for view in [ViewKind::Own, ViewKind::Accessor, ViewKind::Setter] {
                    let hidden: Ident = suffixed(&suffixed(&inner_ident, view.suffix()), NODES_SUFFIX);
                    let named: Ident = suffixed(&suffixed(&nested, view.suffix()), NODES_SUFFIX);
                    reexports.push(quote!(#[doc(hidden)] #inner_vis use #up::#hidden as #named;));
                }
                reexports.push(inner_module);
                (FieldHeldType::Nested(inner_ident.clone()), FieldHeldType::Nested(inner_ident))
            }
            None => match &sub.role {
                Role::Named(path) => (FieldHeldType::Named(path.clone()), FieldHeldType::Named(path.clone())),
                role => {
                    let rebased_ty: Option<Type> = sub.ty.clone().map(rebased);
                    let inside: FieldHeldType = FieldHeldType::Node(role.clone(), untyped(rebased_ty.as_ref()));
                    (inside, FieldHeldType::Node(role.clone(), untyped(sub.ty.as_ref())))
                }
            },
        };
        fields.push(Field { sub, inside, outside });
    }
    let name: &str = shown.rsplit("::").next().unwrap_or(shown);
    // A nested type is defined beside the outer one, so the types it spells resolve as the site's do, and is
    // named in its module by a re-export (spec §4.3).
    let hidden_attrs: TokenStream =
        if *depth == 0 { TokenStream::new() } else { quote!(#[doc(hidden)] #[allow(non_camel_case_types)]) };
    for view in VIEWS {
        let view_ident: Ident = suffixed(ident, view.suffix());
        let doc: String = match view {
            ViewKind::Own => format!(
                "A named sub-graph: its host-node and sub-nodes, as the `node!` that names it makes them. \
                 `{name}Accessor` and `{name}Setter` are its views, `{name}Dto` holds its `pub` sub-nodes' values, \
                 and `{name}{TRAIT_SUFFIX}` is what each of them has."
            ),
            ViewKind::Accessor => format!(
                "The read-only view of `{name}`, which its `accessor()` gives: each node as its `Accessor`, each \
                 sub-graph as its read-only view."
            ),
            ViewKind::Setter => format!(
                "The set-only view of `{name}`, which its `setter()` gives: each source node as its `Setter`, any \
                 other an `Unsettable`."
            ),
            ViewKind::Dto => format!(
                "The values of `{name}`'s `pub` sub-nodes, each of its sub-node's type: plain data, which \
                 `values()` fills from a sub-graph and the set-only view's `set_values()` writes back."
            ),
        };
        // The values' view holds no host-node's value, which has no visibility of its own (spec §4.3). The views of
        // handles hold the host-node as their reserved sub-node `node`, the set-only one's only writing (spec §3.3).
        let host: TokenStream = match view {
            ViewKind::Dto => TokenStream::new(),
            ViewKind::Own | ViewKind::Accessor | ViewKind::Setter => quote! {
                #[doc = "The host-node, the type's reserved sub-node: everything about the node itself."]
                pub node: #lithia::NodeOf<#view_ident>,
            },
        };
        // The values' view holds only `pub` sub-nodes, a nested sub-graph's with all it holds (spec §4.3).
        let public =
            |field: &&Field<'_>| -> bool { view != ViewKind::Dto || matches!(field.sub.vis, Visibility::Public(_)) };
        let view_fields: Vec<TokenStream> = fields
            .iter()
            .filter(public)
            .map(|Field { sub, inside, .. }: &Field<'_>| {
                let (field, nested): (Ident, bool) = (sub.name.unraw(), matches!(inside, FieldHeldType::Nested(_)));
                let doc: String = match (view, nested) {
                    (ViewKind::Dto, true) => format!("The values of the sub-graph `{field}`."),
                    (ViewKind::Dto, false) => format!("The value of the sub-node `{field}`."),
                    (_, true) => format!("The sub-graph `{field}`."),
                    (_, false) => format!("The sub-node `{field}`."),
                };
                let (vis, sub_name, ty): (TokenStream, &Ident, TokenStream) =
                    (rebased_vis(&sub.vis), &sub.name, inside.ty(view, &here, true));
                quote!(#[doc = #doc] #vis #sub_name: #ty,)
            })
            .collect();
        let carried: &TokenStream = attributes.on(view);
        if view == ViewKind::Dto {
            items.extend(quote! {
                #[doc = #doc]
                #cfgs
                #hidden_attrs
                #[allow(dead_code)]
                #carried
                #vis struct #view_ident {
                    #(#view_fields)*
                }
            });
            continue;
        }
        // A view of handles holds its nodes in a hidden struct it derefs to, which only `node!` and lithia fill:
        // its fields are read, never assigned, so no struct literal or assignment parts a sub-node from its host
        // (spec §4.3).
        let nodes: Ident = suffixed(&view_ident, NODES_SUFFIX);
        let nodes_doc: String = format!("The nodes `{name}{}` holds, which it derefs to.", view.suffix());
        items.extend(quote! {
            #[doc = #doc]
            #cfgs
            #hidden_attrs
            #[allow(dead_code)]
            #carried
            #vis struct #view_ident {
                #[doc(hidden)]
                pub(super) __lithia_nodes: #nodes,
            }

            #[doc = #nodes_doc]
            #cfgs
            #[doc(hidden)]
            #[allow(dead_code, non_camel_case_types)]
            #vis struct #nodes {
                #host
                #(#view_fields)*
            }
        });
    }
    items.extend(view_trait(ident, name, &fields, cfgs, &hidden_attrs, &vis));
    let path = |view: ViewKind| -> TokenStream {
        let view_ident: Ident = suffixed(ident, view.suffix());
        quote!(#types #view_ident)
    };
    let nodes_path = |view: ViewKind| -> TokenStream {
        let nodes: Ident = suffixed(&suffixed(ident, view.suffix()), NODES_SUFFIX);
        quote!(#types #nodes)
    };
    let trait_ident: Ident = suffixed(ident, TRAIT_SUFFIX);
    let view_trait: TokenStream = quote!(#types #trait_ident);
    for view in VIEWS {
        impls.extend(impls_of(layout, view, &path, &nodes_path, &view_trait, shown, node_path, &fields, context));
    }
    if reexports.is_empty() {
        return TokenStream::new();
    }
    let module_doc: String = format!("The types of the sub-graphs nested in `{name}`, their views and their traits.");
    // A module inside another takes its `cfg`s from it.
    let none: TokenStream = TokenStream::new();
    let cfgs: &TokenStream = if *depth == 0 { cfgs } else { &none };
    // The module stands where its outer type's re-exports do: in the types' module, or a nested type's module.
    let module_vis: TokenStream = rebased_vis_by(attributes.vis(), depth + 1);
    quote! {
        #[doc = #module_doc]
        #cfgs
        #module_vis mod #module {
            #(#reexports)*
        }
    }
}

/// The trait every view of the named type `ident`, shown as `name`, implements: an associated type and a getter for
/// each `pub` sub-node, as each view holds it; a nested sub-graph's bound by its own trait (spec §4.3).
fn view_trait(
    ident: &Ident,
    name: &str,
    fields: &[Field<'_>],
    cfgs: &TokenStream,
    hidden_attrs: &TokenStream,
    vis: &TokenStream,
) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let trait_ident: Ident = suffixed(ident, TRAIT_SUFFIX);
    let doc: String = format!(
        "What every view of `{name}` has, `{name}` itself, `{name}Accessor`, `{name}Setter` and `{name}Dto`: each \
         `pub` sub-node, as that view holds it."
    );
    let members: Vec<TokenStream> = fields
        .iter()
        .filter_map(|field: &Field<'_>| {
            let Field { sub, inside, .. }: &Field<'_> = field;
            if !matches!(sub.vis, Visibility::Public(_)) {
                return None;
            }
            let (assoc, label, getter): (Ident, Ident, &Ident) =
                (nested_name(&sub.name).ok()?, sub.name.unraw(), &sub.name);
            let what: &str = if matches!(inside, FieldHeldType::Nested(_)) { "sub-graph" } else { "sub-node" };
            let (assoc_doc, getter_doc): (String, String) =
                (format!("The {what} `{label}`, as a view holds it."), format!("The {what} `{label}`."));
            let bound: Option<TokenStream> = inside.bound().map(|bound: TokenStream| quote!(: #bound));
            Some(quote! {
                #[doc = #assoc_doc]
                type #assoc #bound;
                #[doc = #getter_doc]
                fn #getter(&self) -> &<Self as #trait_ident>::#assoc;
            })
        })
        .collect();
    quote! {
        #[doc = #doc]
        #cfgs
        #hidden_attrs
        #[allow(dead_code)]
        #vis trait #trait_ident: #lithia::Views + #lithia::SubGraphType {
            #(#members)*
        }
    }
}

/// A sub-node's type, or the stand-in for one not written, which `node!` reports at the sub-node.
fn untyped(ty: Option<&Type>) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    match ty {
        Some(ty) => ty.to_token_stream(),
        None => quote!(#lithia::__private::Untyped),
    }
}
