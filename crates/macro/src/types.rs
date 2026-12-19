// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `lithia::types!()`: the types of a module's named sub-graphs and leaves, read from its file (spec §3.7, §4.3).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use proc_macro2::{Literal, Span, TokenStream, TokenTree};
use quote::{ToTokens, format_ident, quote};
use syn::ext::IdentExt;
use syn::visit::{self, Visit};
use syn::visit_mut::{self, VisitMut};
use syn::{Ident, Type, Visibility};

use lithia_parsing::{
    Collision, FileSites, Handle, Inferred, Layout, Local, LocalKind, Looked, NodeInput, NotFound, Placement, Position,
    Rival, Role, Site, Sub, built_together, included, module_name, nested_name, sites_of,
};

use crate::carried;
use crate::node::TYPES_MODULE;

/// Why `types!()` defines nothing where it is given no file, and how rust-analyzer gives it one.
pub(crate) const NO_FILE: &str = "lithia::types!() reads its module's file for the sub-graphs it names, and was \
     given no file: rust-analyzer gives a macro its file only under its postcard protocol, with \
     `RUST_ANALYZER_USE_POSTCARD=1` in its environment (in VS Code, `\"rust-analyzer.server.extraEnv\": \
     { \"RUST_ANALYZER_USE_POSTCARD\": \"1\" }`); rustc always gives it, so builds are unaffected";

/// Why a `types!()` inside an item defines nothing.
const IN_ITEM: &str = "lithia::types!() stands among its module's items, not inside a function, impl, trait or \
                       `const`: the types it defines are its module's";

/// Expands `types!(…)` at `line` and `column` of `file`, which messages call `shown`: its input is the attributes
/// it puts on every struct it defines, before `ecosystem`'s, which the crate's dependencies ask for (spec §4.3).
pub(crate) fn expand(
    input: TokenStream,
    file: Option<&Path>,
    shown: &str,
    line: usize,
    column: usize,
    ecosystem: TokenStream,
) -> TokenStream {
    let (mut attributes, mut out): (TokenStream, TokenStream) = carried::given(input);
    attributes.extend(ecosystem);
    let Some(file): Option<&Path> = file else {
        out.extend(error(Span::call_site(), NO_FILE));
        return out;
    };
    // A standalone doctest's call is found in the doc comment its code comes from (spec §4.3).
    let (sites, at): (Arc<FileSites>, Position) = match sites_of(file, line, column, Looked::Types) {
        Ok(found) => found,
        Err(why) => {
            out.extend(not_found(why, shown));
            return out;
        }
    };
    // The files the module `include!`s are among its items, and so are their named sites (spec §4.3).
    let inner: Vec<(String, Arc<FileSites>)> = match sites.call_module(at.line, at.column) {
        Ok(module) => included(file, &sites, &module)
            .into_iter()
            .map(|(path, sites): (PathBuf, Arc<FileSites>)| (path.display().to_string(), sites))
            .collect(),
        Err(_) => Vec::new(),
    };
    out.extend(of_sites(&sites, &inner, shown, at.line, at.column, &attributes));
    out
}

/// A name `types!()` defines among its module's items, for a site built under `cfgs`.
struct Defined {
    name: String,
    cfgs: Vec<String>,
    /// What it is, for a message: "the type of the sub-graph at …".
    what: String,
}

/// The types of the module of the `types!()` call at `line` and `column` of `sites`, and of its included files, `inner`
/// as messages show them, each struct carrying `attributes`; an error for each name taken twice and type not defined.
pub(crate) fn of_sites(
    sites: &FileSites,
    inner: &[(String, Arc<FileSites>)],
    shown: &str,
    line: usize,
    column: usize,
    attributes: &TokenStream,
) -> TokenStream {
    let at = |position: Position| -> String { format!("{shown}:{}:{}", position.line, position.column) };
    match sites.placement(line, column) {
        Ok(Placement::First) => {}
        Ok(Placement::InItem) => return error(Span::call_site(), IN_ITEM),
        Ok(Placement::Again(first)) => {
            let message: String = format!(
                "lithia::types!() stands once in a module, and this module calls it at {} already, which defines \
                 the types of all its named sub-graphs",
                at(first)
            );
            return error(Span::call_site(), &message);
        }
        Err(why) => return not_found(why, shown),
    }
    let (named, collisions): (Vec<Site>, Vec<Collision>) =
        match (sites.named_sites(line, column), sites.collisions(line, column)) {
            (Ok(named), Ok(collisions)) => (named, collisions),
            (Err(why), _) | (_, Err(why)) => return not_found(why, shown),
        };
    let mut out: TokenStream = TokenStream::new();
    // Each named site with how messages show its file: this one's, or an included one's.
    let mut named: Vec<(Site, &str)> = named.into_iter().map(|site: Site| (site, shown)).collect();
    let mut collisions: Vec<(Collision, &str)> =
        collisions.into_iter().map(|collision: Collision| (collision, shown)).collect();
    for (file, included) in inner {
        named.extend(included.module_named(&[]).into_iter().map(|site: Site| (site, file.as_str())));
        collisions.extend(included.module_collisions(&[]).iter().map(|c: &Collision| (c.clone(), file.as_str())));
    }
    for (Collision { name, site, rival }, file) in &collisions {
        let at = |position: Position| -> String { format!("{file}:{}:{}", position.line, position.column) };
        let clash = |name: &str, site: Position, verb: &str, item: Position| -> String {
            format!(
                "lithia::types!() generates the type `{name}` for the `node!` at {}, whose `let` names it, and this \
                 module {verb} `{name}` at {}; rename one of the two",
                at(site),
                at(item)
            )
        };
        let message: String = match rival {
            Rival::Site(earlier) => {
                format!("`{name}` names two `node!`s of this module, at {} and at {}", at(*earlier), at(*site))
            }
            Rival::Item(item) => clash(name, *site, "declares", *item),
            Rival::Import(item) => clash(name, *site, "imports", *item),
            Rival::Route(earlier) => format!(
                "two sub-graphs of this module take the route `{name}`, at {} and at {}; bind one by another name",
                at(*earlier),
                at(*site)
            ),
        };
        out.extend(error(Span::call_site(), &message));
    }
    // The types are defined in a module of their own, whose name the module may not take (spec §4.3).
    if let Ok(Some(item)) = sites.declared(line, column, TYPES_MODULE, &[]) {
        let message: String = format!(
            "this module declares `{TYPES_MODULE}` at {}, the module in which lithia::types!() defines its types; \
             rename it",
            at(item)
        );
        return error(Span::call_site(), &message);
    }
    let mut items: TokenStream = TokenStream::new();
    let mut impls: TokenStream = TokenStream::new();
    let mut defined: Vec<Defined> = Vec::new();
    for (site, file) in &named {
        let at = |position: Position| -> String { format!("{file}:{}:{}", position.line, position.column) };
        if !site.sub_graph {
            let leaf: Option<TokenStream> = leaf(site, &at(site.position), &mut defined, &mut out);
            items.extend(leaf);
            continue;
        }
        let Some(mut layout): Option<Layout> = site.input().as_ref().and_then(NodeInput::layout) else { continue };
        // A field's handle and type, where not written, are what its file says where its value is bound.
        layout.infer(&site.inferred);
        let name: String = site.name();
        let place: String = at(site.position);
        let mut mentions: Mentions = Mentions(Vec::new());
        mentions.layout(&layout);
        let mut refusals: Vec<String> = unnameable(site, &mentions, &name, &place);
        refusals.extend(nested_refusals(&layout, &name, &name, &place));
        let mut names: Vec<Defined> = vec![Defined {
            name: name.clone(),
            cfgs: site.cfgs.clone(),
            what: format!("the type of the sub-graph at {place}"),
        }];
        if has_graphs(&layout) {
            let module: String = module_name(&name).unraw().to_string();
            let declared: Option<Position> = sites.declared(line, column, &module, &site.cfgs).ok().flatten();
            if let Some(item) = declared {
                refusals.push(format!(
                    "`{name}` at {place} holds sub-graphs, whose types go in the module `{module}`, and this module \
                     declares `{module}` at {shown}:{}:{}",
                    item.line, item.column
                ));
            }
            let what: String = format!("the module of the types nested in `{name}` at {place}");
            names.push(Defined { name: module, cfgs: site.cfgs.clone(), what });
        }
        refusals.extend(coinciding(&names, &defined));
        if !refusals.is_empty() {
            refusals.iter().for_each(|message: &String| out.extend(error(Span::call_site(), message)));
            continue;
        }
        defined.extend(names);
        let kind: Ident = kind_param(spelled(&layout));
        let context: Context<'_> = Context { cfgs: &cfgs_of(site), attributes, kind: &kind, site: site.position };
        let ident: Ident = Ident::new(&name, Span::call_site());
        let tree: Tree<'_> = Tree { ident: &ident, chain: vec![name.clone()], shown: name.clone(), depth: 0 };
        let module: TokenStream = define(&layout, &tree, &site.url(), &context, &mut items, &mut impls);
        items.extend(module);
    }
    // Each type is defined in a module of its own and brought in by a glob, so a user's glob import of
    // another type of its name makes the name ambiguous where it is used, rather than hide that type
    // (spec §4.3); `use super::*` lets the types they spell resolve as the module's do.
    let module: Ident = Ident::new(TYPES_MODULE, Span::call_site());
    out.extend(quote! {
        #[doc = "The types lithia::types!() defines for this module, which it brings in by a glob."]
        mod #module {
            #[allow(unused_imports)]
            use super::*;
            #items
        }
        #[allow(unused_imports)]
        pub use self::#module::*;
        #impls
    });
    out
}

/// The `cfg`s of a site as attributes, which every item of its types carries.
fn cfgs_of(site: &Site) -> TokenStream {
    site.cfgs.iter().filter_map(|cfg: &String| cfg.parse::<TokenStream>().ok()).collect()
}

/// The alias a named leaf's `let` names, `pub type Bar<K = Own> = <K as Kind>::Source<u32>;`, its handle in each
/// kind, defined in the types' module; errors go to `out`, and its name to `defined` (spec §4.3).
fn leaf(site: &Site, place: &str, defined: &mut Vec<Defined>, out: &mut TokenStream) -> Option<TokenStream> {
    let name: String = site.name();
    let found: Option<&Inferred> = site.inferred.iter().find(|leaf: &&Inferred| leaf.path.is_empty());
    let ty: Option<Type> =
        found.and_then(|leaf: &Inferred| leaf.ty.as_deref()).and_then(|ty: &str| syn::parse_str::<Type>(ty).ok());
    let names: Vec<Defined> =
        vec![Defined { name: name.clone(), cfgs: site.cfgs.clone(), what: format!("the type of the node at {place}") }];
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
    let ident: Ident = Ident::new(&name, Span::call_site());
    let kind: Ident = kind_param(ty.to_token_stream());
    // A type the file does not say is the stand-in, which the leaf's `node!` reports at its value.
    let value: TokenStream = untyped(ty.map(rebased).as_ref());
    let member: Ident = match found.map(|leaf: &Inferred| &leaf.handle) {
        Some(Handle::Named(graph)) => {
            let graph: syn::Path = syn::parse_str(graph).ok()?;
            let handle: TokenStream = named_type(&graph, &kind, &TokenStream::new(), true);
            return Some(alias(site, &ident, &kind, &handle));
        }
        Some(Handle::Derived) => format_ident!("Derived"),
        Some(Handle::Accessor) => format_ident!("Accessor"),
        Some(Handle::Source) | None => format_ident!("Source"),
    };
    Some(alias(site, &ident, &kind, &quote!(<#kind as ::lithia::Kind>::#member<#value>)))
}

/// A named leaf's alias of `handle`, in the kind `kind`, carrying its site's `cfg`s.
fn alias(site: &Site, ident: &Ident, kind: &Ident, handle: &TokenStream) -> TokenStream {
    let cfgs: TokenStream = cfgs_of(site);
    let doc: String = format!(
        "A named node's handle, as its `node!` makes it; `{ident}<Accessor>` and `{ident}<Setter>` are its views, \
         and `{ident}<DTO>` its value."
    );
    // A bound on an alias's parameter is not enforced, so `K` has none: `Kind`'s path is checked where it is used.
    quote! {
        #[doc = #doc]
        #cfgs
        pub type #ident<#kind = ::lithia::Own> = #handle;
    }
}

/// Each of `names`, which one site defines, that coincides with another of them or one `defined` before.
fn coinciding(names: &[Defined], defined: &[Defined]) -> Vec<String> {
    let mut refusals: Vec<String> = Vec::new();
    for (at, new) in names.iter().enumerate() {
        let earlier: Option<&Defined> = defined
            .iter()
            .chain(&names[..at])
            .find(|old: &&Defined| old.name == new.name && built_together(&old.cfgs, &new.cfgs));
        if let Some(old) = earlier {
            refusals.push(format!(
                "`{}` is defined twice in this module: as {} and as {}; name one apart",
                new.name, old.what, new.what
            ));
        }
    }
    refusals
}

/// The names in the types a site spells, `mentions`, that its enclosing items bring into scope, which its
/// type, defined at module level, cannot name.
fn unnameable(site: &Site, mentions: &Mentions, name: &str, place: &str) -> Vec<String> {
    let mut refusals: Vec<String> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for Local { name: local, kind, owner } in &site.locals {
        if seen.contains(&local.as_str()) || !mentions.0.contains(local) {
            continue;
        }
        seen.push(local);
        let what: &str = match kind {
            LocalKind::Parameter => "a parameter of",
            LocalKind::SelfType => "the self type of",
            LocalKind::Item => "declared inside",
            LocalKind::Import => "imported inside",
        };
        refusals.push(format!(
            "`{local}` is {what} `{owner}`, which `{name}` at {place} cannot name: lithia::types!() defines it \
             among its module's items"
        ));
    }
    refusals
}

/// The first identifier of each path and each lifetime in the types visited, as a type's scope resolves them.
struct Mentions(Vec<String>);

impl Mentions {
    /// Visits the types a layout spells, its nested sub-graphs' included.
    fn layout(&mut self, layout: &Layout) {
        self.visit_type(&layout.host_ty);
        for sub in &layout.subs {
            if let Some(ty) = &sub.ty {
                self.visit_type(ty);
            }
            if let Some(inner) = &sub.nested {
                self.layout(inner);
            }
        }
    }
}

impl<'ast> Visit<'ast> for Mentions {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        if path.leading_colon.is_none()
            && let Some(first) = path.segments.first()
        {
            self.0.push(first.ident.unraw().to_string());
        }
        visit::visit_path(self, path);
    }

    fn visit_lifetime(&mut self, lifetime: &'ast syn::Lifetime) {
        self.0.push(format!("'{}", lifetime.ident));
    }
}

/// Why the types nested in `layout`, the named type `path` of the site named `name`, cannot be defined:
/// a field with no name in PascalCase, or two names alike in one module.
fn nested_refusals(layout: &Layout, path: &str, name: &str, place: &str) -> Vec<String> {
    let mut refusals: Vec<String> = Vec::new();
    let module: String = module_name(path.rsplit("::").next().unwrap_or(path)).unraw().to_string();
    let prefix: String = match path.rsplit_once("::") {
        Some((outer, _)) => format!("{outer}::{module}"),
        None => module.clone(),
    };
    let mut names: Vec<(String, String)> = Vec::new();
    for sub in &layout.subs {
        let Some(inner) = &sub.nested else { continue };
        let field: Ident = sub.name.unraw();
        let nested: Ident = match nested_name(&sub.name) {
            Ok(nested) => nested,
            Err(why) => {
                refusals.push(format!(
                    "the sub-graph `{field}` of `{name}` at {place} has no type of its own: {why}; name the field apart"
                ));
                continue;
            }
        };
        names.push((nested.to_string(), format!("the type of the sub-graph `{field}`")));
        if has_graphs(inner) {
            let nested_module: String = module_name(&nested.to_string()).unraw().to_string();
            names.push((nested_module, format!("the module of the types nested in the sub-graph `{field}`")));
        }
        refusals.extend(nested_refusals(inner, &format!("{prefix}::{nested}"), name, place));
    }
    for (at, (nested, what)) in names.iter().enumerate() {
        if let Some((_, first)) = names[..at].iter().find(|(earlier, _): &&(String, String)| earlier == nested) {
            refusals.push(format!(
                "`{prefix}::{nested}` is defined twice in `{name}` at {place}: as {first} and as {what}; name one of \
                 the fields apart"
            ));
        }
    }
    refusals
}

/// What every item of one named site's types carries: its `cfg`s, the attributes on each struct, the kind
/// parameter's name, its call.
struct Context<'a> {
    cfgs: &'a TokenStream,
    attributes: &'a TokenStream,
    kind: &'a Ident,
    site: Position,
}

/// A compile_error! at `span`.
fn error(span: Span, message: &str) -> TokenStream {
    syn::Error::new(span, message).to_compile_error()
}

/// The error for a file whose sites cannot be read.
fn not_found(why: NotFound, shown: &str) -> TokenStream {
    let message: String = match why {
        NotFound::Unread => format!("lithia::types!() could not read its file, {shown}"),
        NotFound::Unparsed => {
            format!("lithia::types!() could not parse its file, {shown}, to find the sub-graphs it names")
        }
        NotFound::NoCall => "lithia::types!() is not where its file has it: it stands in a module's own source, at \
                             item position, not in what another macro writes"
            .to_owned(),
    };
    error(Span::call_site(), &message)
}

/// Whether a layout holds a nested sub-graph, whose type goes in a module of its own.
fn has_graphs(layout: &Layout) -> bool {
    layout.subs.iter().any(|sub: &Sub| sub.nested.is_some())
}

/// The types a layout spells, its nested sub-graphs' included.
fn spelled(layout: &Layout) -> TokenStream {
    fn spell(layout: &Layout, out: &mut TokenStream) {
        layout.host_ty.to_tokens(out);
        for sub in &layout.subs {
            sub.ty.to_tokens(out);
            if let Role::Named(name) = &sub.role {
                name.to_tokens(out);
            }
            if let Some(inner) = &sub.nested {
                spell(inner, out);
            }
        }
    }
    let mut types: TokenStream = TokenStream::new();
    spell(layout, &mut types);
    types
}

/// The kind parameter's name: `K`, unless one of the `types` spelled names a `K` of its own.
fn kind_param(types: TokenStream) -> Ident {
    fn mentions(tokens: TokenStream, name: &str) -> bool {
        tokens.into_iter().any(|tree: TokenTree| match tree {
            TokenTree::Ident(ident) => ident == name,
            TokenTree::Group(group) => mentions(group.stream(), name),
            _ => false,
        })
    }
    ["K", "Kind", "KindOf"]
        .into_iter()
        .find(|name: &&str| !mentions(types.clone(), name))
        .map_or_else(|| format_ident!("__LithiaKind"), |name: &str| Ident::new(name, Span::call_site()))
}

/// `super::super::…`, `depth` times.
fn supers(depth: usize) -> TokenStream {
    let supers: Vec<TokenStream> = (0..depth).map(|_: usize| quote!(super)).collect();
    quote!(#(#supers)::*)
}

/// What a field of `role` holds in `kind` for a node of `ty`, by a path that starts with the kind, `K::Source<u32>`,
/// which rustc's derives bound; a named sub-graph's is `K::Graph<Size<K>>` (`named_type`) (spec §4.3).
fn role_type(role: &Role, kind: &Ident, ty: &TokenStream, types: &TokenStream, inside: bool) -> TokenStream {
    let member: Ident = match role {
        Role::Derived => format_ident!("Derived"),
        Role::Accessor => format_ident!("Accessor"),
        Role::Source | Role::Graph(_) => format_ident!("Source"),
        Role::Named(path) => {
            let named: TokenStream = named_type(path, kind, types, inside);
            return quote!(#kind::Graph<#named>);
        }
    };
    quote!(#kind::#member<#ty>)
}

/// A named sub-graph's type in `kind`: `Size<K>` by `types`, the types' module's path, or another module's by its
/// path, written one module up where spelled `inside` the types' module.
fn named_type(path: &syn::Path, kind: &Ident, types: &TokenStream, inside: bool) -> TokenStream {
    if path.segments.len() == 1 {
        return quote!(#types #path<#kind>);
    }
    let mut path: syn::Path = path.clone();
    if inside {
        Rebase.visit_path_mut(&mut path);
    }
    quote!(#path<#kind>)
}

/// The path to the types' module from the module `types!()` stands in, `self::lithia_types::`.
fn types_path() -> TokenStream {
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
fn rebased(mut ty: Type) -> Type {
    Rebase.visit_type_mut(&mut ty);
    ty
}

/// A visibility written in the module `types!()` stands in, as the types' module inside it spells it, so a field
/// is visible where it was written to be: private is `pub(super)`, `pub(super)` is `pub(in super::super)`.
fn rebased_vis(vis: &Visibility) -> TokenStream {
    match vis {
        Visibility::Public(_) => quote!(pub),
        Visibility::Inherited => quote!(pub(super)),
        Visibility::Restricted(restricted) if restricted.path.is_ident("crate") => vis.to_token_stream(),
        Visibility::Restricted(restricted) => {
            let mut path: syn::Path = (*restricted.path).clone();
            if path.segments.first().is_some_and(|first: &syn::PathSegment| first.ident == "crate") {
                return vis.to_token_stream();
            }
            Rebase.visit_path_mut(&mut path);
            quote!(pub(in #path))
        }
    }
}

/// One named type: its struct's identifier at the site's module, the names from the site's type to it,
/// `Pos` then `Size`, as its `NAME` shows it, `pos::Size`, and how many modules below the site's it is reached.
struct Tree<'a> {
    ident: &'a Ident,
    chain: Vec<String>,
    shown: String,
    depth: usize,
}

/// The hidden name of a nested type, at the site's module: `__lithia_Pos__Size` for `pos::Size`, and
/// `__lithia_Pos__Size_Inner` for `pos::size::Inner`, which no two chains share.
fn hidden(chain: &[String]) -> Ident {
    format_ident!("__lithia_{}__{}", chain[0], chain[1..].join("_"))
}

/// Defines `tree`'s type and those nested in it, under hidden names, in `items`, the types' module's, and their
/// impls in `impls`; returns the module naming the nested ones, `pub mod pos { pub use super::__lithia_Pos__Size as Size; }`.
fn define(
    layout: &Layout,
    tree: &Tree<'_>,
    route: &str,
    context: &Context<'_>,
    items: &mut TokenStream,
    impls: &mut TokenStream,
) -> TokenStream {
    let Context { cfgs, attributes, kind, .. }: &Context<'_> = context;
    let Tree { ident, chain, shown, depth }: &Tree<'_> = tree;
    let last: &String = chain.last().unwrap_or(&chain[0]);
    let module: Ident = module_name(last);
    let up: TokenStream = supers(depth + 1);
    let (here, types): (TokenStream, TokenStream) = (TokenStream::new(), types_path());
    let mut reexports: Vec<TokenStream> = Vec::new();
    let mut fields: Vec<TokenStream> = Vec::new();
    // The fields' types as the impls spell them, in the module `types!()` stands in.
    let mut field_types: Vec<TokenStream> = Vec::new();
    for sub in &layout.subs {
        let Sub { vis, name: sub_name, ty, role, .. }: &Sub = sub;
        let inner: Option<(&Layout, Ident)> = sub.nested.as_ref().zip(nested_name(sub_name).ok());
        let (field_type, site_type, doc): (TokenStream, TokenStream, String) = match inner {
            Some((inner, nested)) => {
                let mut inner_chain: Vec<String> = chain.clone();
                inner_chain.push(nested.to_string());
                let inner_ident: Ident = hidden(&inner_chain);
                let inner_shown: String = match shown.rsplit_once("::") {
                    Some((outer, _)) => format!("{outer}::{module}::{nested}"),
                    None => format!("{module}::{nested}"),
                };
                let inner_route: String = format!("{route}/{}", sub_name.unraw());
                let inner_tree: Tree<'_> =
                    Tree { ident: &inner_ident, chain: inner_chain, shown: inner_shown, depth: depth + 1 };
                let inner_module: TokenStream = define(inner, &inner_tree, &inner_route, context, items, impls);
                reexports.push(quote! {
                    #[doc(inline)]
                    pub use #up::#inner_ident as #nested;
                    #inner_module
                });
                let doc: String = format!("The sub-graph `{}`.", sub_name.unraw());
                // Held through the kind, as a named type of another site is, so a derive bounds it (spec §4.3).
                (quote!(#kind::Graph<#inner_ident<#kind>>), quote!(#kind::Graph<#types #inner_ident<#kind>>), doc)
            }
            None => {
                let rebased_ty: Option<Type> = ty.clone().map(rebased);
                let handle: TokenStream = role_type(role, kind, &untyped(rebased_ty.as_ref()), &here, true);
                let site_type: TokenStream = role_type(role, kind, &untyped(ty.as_ref()), &types, false);
                (handle, site_type, format!("The sub-node `{}`.", sub_name.unraw()))
            }
        };
        let vis: TokenStream = rebased_vis(vis);
        fields.push(quote!(#[doc = #doc] #vis #sub_name: #field_type,));
        field_types.push(site_type);
    }
    let host_here: TokenStream =
        role_type(&layout.host, kind, &rebased(layout.host_ty.clone()).to_token_stream(), &here, true);
    let host: TokenStream = role_type(&layout.host, kind, &layout.host_ty.to_token_stream(), &types, false);
    let name: &str = shown.rsplit("::").next().unwrap_or(shown);
    let doc: String = format!(
        "A named sub-graph: its host-node and sub-nodes, as the `node!` that names it makes them. \
         `{name}<Accessor>` and `{name}<Setter>` are its views, and `{name}<DTO>` holds its sub-nodes' values."
    );
    // A nested type is defined beside the outer one, so the types it spells resolve as the site's do, and is
    // named in its module by a re-export (spec §4.3).
    let hidden_attrs: TokenStream =
        if *depth == 0 { TokenStream::new() } else { quote!(#[doc(hidden)] #[allow(non_camel_case_types)]) };
    items.extend(quote! {
        #[doc = #doc]
        #cfgs
        #hidden_attrs
        #[allow(dead_code)]
        #attributes
        pub struct #ident<#kind: ::lithia::Kind = ::lithia::Own> {
            pub(super) __lithia_host: #host_here,
            #(#fields)*
        }
    });
    impls.extend(impls_of(layout, &quote!(#types #ident), shown, route, &host, &field_types, context));
    if reexports.is_empty() {
        return TokenStream::new();
    }
    let module_doc: String = format!("The types of the sub-graphs nested in `{name}`.");
    // A module inside another takes its `cfg`s from it.
    let none: TokenStream = TokenStream::new();
    let cfgs: &TokenStream = if *depth == 0 { cfgs } else { &none };
    quote! {
        #[doc = #module_doc]
        #cfgs
        pub mod #module {
            #(#reexports)*
        }
    }
}

/// A sub-node's type, or the stand-in for one not written, which `node!` reports at the sub-node.
fn untyped(ty: Option<&Type>) -> TokenStream {
    match ty {
        Some(ty) => ty.to_token_stream(),
        None => quote!(::lithia::__private::Untyped),
    }
}

/// The impls of the named type whose struct is `path`, shown as `shown`: its traits, the host-node's
/// operations by what its kind's handle offers, and its views; `host` and `field_types` are its fields' types.
fn impls_of(
    layout: &Layout,
    path: &TokenStream,
    shown: &str,
    route: &str,
    host: &TokenStream,
    field_types: &[TokenStream],
    context: &Context<'_>,
) -> TokenStream {
    let Context { cfgs, kind: k, site, .. }: &Context<'_> = context;
    let names: Vec<&Ident> = layout.subs.iter().map(|sub: &Sub| &sub.name).collect();
    let labels: Vec<String> = names.iter().map(|name: &&Ident| name.unraw().to_string()).collect();
    let value: &Type = &layout.host_ty;
    let (line, column): (Literal, Literal) =
        (Literal::usize_unsuffixed(site.line), Literal::usize_unsuffixed(site.column));
    let generic: TokenStream = quote!(impl<#k: ::lithia::Kind>);
    let readable: TokenStream =
        quote!(#host: ::lithia::Readable<Value = #value>, #(#field_types: ::lithia::Readable,)*);
    let source: bool = matches!(layout.host, Role::Source);
    let writes: TokenStream = if source {
        quote! {
            /// Replaces the host-node's value; every read sees it immediately. Panics on a ghost.
            #[track_caller]
            pub fn set(&self, value: #value)
            where
                #host: ::lithia::Writable<Value = #value>,
            {
                ::lithia::Writable::set(&self.__lithia_host, value);
            }

            /// Like `set`, but hands the value back in `Err(Rejected(value))` instead of panicking.
            #[track_caller]
            pub fn try_set(&self, value: #value) -> ::core::result::Result<(), ::lithia::Rejected<#value>>
            where
                #host: ::lithia::Writable<Value = #value>,
            {
                ::lithia::Writable::try_set(&self.__lithia_host, value)
            }

            /// Replaces the host-node's value with `f` of the current one. Panics on a ghost.
            #[track_caller]
            pub fn update(&self, f: impl ::core::ops::FnOnce(&#value) -> #value)
            where
                #host: ::lithia::__private::Update<Value = #value>,
            {
                ::lithia::__private::Update::__lithia_update(&self.__lithia_host, f);
            }

            /// Like `update`, but returns `Err(Ghosted)` instead of panicking.
            #[track_caller]
            pub fn try_update(
                &self,
                f: impl ::core::ops::FnOnce(&#value) -> #value,
            ) -> ::core::result::Result<(), ::lithia::Ghosted>
            where
                #host: ::lithia::__private::Update<Value = #value>,
            {
                ::lithia::__private::Update::__lithia_try_update(&self.__lithia_host, f)
            }

            /// Mutates a copy of the host-node's value in place and publishes it. Panics on a ghost.
            #[track_caller]
            pub fn modify(&self, f: impl ::core::ops::FnOnce(&mut #value))
            where
                #host: ::lithia::__private::Modify<Value = #value>,
            {
                ::lithia::__private::Modify::__lithia_modify(&self.__lithia_host, f);
            }

            /// Like `modify`, but returns `Err(Ghosted)` instead of panicking.
            #[track_caller]
            pub fn try_modify(&self, f: impl ::core::ops::FnOnce(&mut #value)) -> ::core::result::Result<(), ::lithia::Ghosted>
            where
                #host: ::lithia::__private::Modify<Value = #value>,
            {
                ::lithia::__private::Modify::__lithia_try_modify(&self.__lithia_host, f)
            }
        }
    } else {
        TokenStream::new()
    };
    let writable: TokenStream = if source {
        quote! {
            #cfgs
            #generic ::lithia::Writable for #path<#k>
            where
                #host: ::lithia::Writable<Value = #value>,
            {
                type Value = #value;

                #[track_caller]
                fn set(&self, value: #value) {
                    ::lithia::Writable::set(&self.__lithia_host, value);
                }

                #[track_caller]
                fn try_set(&self, value: #value) -> ::core::result::Result<(), ::lithia::Rejected<#value>> {
                    ::lithia::Writable::try_set(&self.__lithia_host, value)
                }
            }
        }
    } else {
        TokenStream::new()
    };
    // A host-node of `()` is never `Display`, and an impl that never applies would still conflict with the user's
    // own (spec §4.3).
    let display: TokenStream = if matches!(value, Type::Tuple(unit) if unit.elems.is_empty()) {
        TokenStream::new()
    } else {
        quote! {
            /// Formats the host-node's value as its handle does.
            #cfgs
            #generic ::core::fmt::Display for #path<#k>
            where
                #host: ::core::fmt::Display,
            {
                fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                    ::core::fmt::Display::fmt(&self.__lithia_host, f)
                }
            }
        }
    };
    let own: TokenStream = quote!(#path<::lithia::Own>);
    // A kind may hold values, `DTO`, so the type is `Clone` and `Debug` where what it holds is (spec §4.3).
    quote! {
        #cfgs
        #generic ::core::clone::Clone for #path<#k>
        where
            #host: ::core::clone::Clone,
            #(#field_types: ::core::clone::Clone,)*
        {
            fn clone(&self) -> Self {
                Self {
                    __lithia_host: ::core::clone::Clone::clone(&self.__lithia_host),
                    #(#names: ::core::clone::Clone::clone(&self.#names),)*
                }
            }
        }

        #cfgs
        #generic ::core::fmt::Debug for #path<#k>
        where
            #host: ::core::fmt::Debug,
        {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.debug_struct(#shown).field("host", &self.__lithia_host).finish_non_exhaustive()
            }
        }

        #display

        #cfgs
        #generic ::lithia::Generated for #path<#k> {
            const NAME: &'static str = #shown;
            const URL: &'static str = ::core::concat!(::core::module_path!(), "/", #route);
            const SITE: &'static str = ::core::concat!(::core::file!(), ":", #line, ":", #column);
            const SUBTLES: &'static [&'static str] = &[#(#labels),*];
        }

        #cfgs
        #[allow(dead_code)]
        #generic #path<#k> {
            /// The host-node's handle.
            pub fn host(&self) -> &#host {
                &self.__lithia_host
            }

            /// The stable name of this type, `Generated::NAME`.
            pub fn name(&self) -> &'static str {
                <Self as ::lithia::Generated>::NAME
            }

            /// This sub-graph's route, `Generated::URL`: its module path, item path and binding.
            pub fn url(&self) -> &'static str {
                <Self as ::lithia::Generated>::URL
            }

            /// Where its `node!` call is written, `Generated::SITE`, as `file:line:column`.
            pub fn site(&self) -> &'static str {
                <Self as ::lithia::Generated>::SITE
            }

            /// The names of its subtles, its sub-nodes, in the order they are declared: `Generated::SUBTLES`.
            pub fn subtles(&self) -> &'static [&'static str] {
                <Self as ::lithia::Generated>::SUBTLES
            }

            /// The host-node's current value. Panics if it is a ghost under `disposed: FAIL`.
            #[track_caller]
            pub fn get(&self) -> ::lithia::Ref<#value>
            where
                #host: ::lithia::Readable<Value = #value>,
            {
                ::lithia::Readable::get(&self.__lithia_host)
            }

            /// The host-node's current value, or `Err(Ghosted)` where `get` would panic.
            #[must_use = "a read has no effect; use the value or drop the call"]
            pub fn try_get(&self) -> ::core::result::Result<::lithia::Ref<#value>, ::lithia::Ghosted>
            where
                #host: ::lithia::Readable<Value = #value>,
            {
                ::lithia::Readable::try_get(&self.__lithia_host)
            }

            /// Stream of the host-node's own values from now on.
            #[must_use = "a stream does nothing unless polled"]
            pub fn changes(&self) -> ::lithia::Changes<#value>
            where
                #host: ::lithia::Readable<Value = #value>,
            {
                ::lithia::Readable::changes(&self.__lithia_host)
            }

            /// Lets the host-node live by its handles alone, its sub-nodes' included.
            #[must_use = "a scoped node lives only while its handles do; bind this one"]
            pub fn scoped(self) -> Self
            where
                #host: ::lithia::__private::Scope,
            {
                Self { __lithia_host: ::lithia::__private::Scope::__lithia_scoped(self.__lithia_host), ..self }
            }

            #writes
        }

        #cfgs
        #[allow(dead_code)]
        #generic #path<#k>
        where
            #readable
        {
            /// Clones the sub-graph for a body, recorded as a capture its body only reads.
            #[doc(hidden)]
            pub fn __lithia_capture_ro(&self) -> Self
            where
                Self: ::core::clone::Clone,
            {
                ::lithia::__private::read_only_clone(self)
            }

            /// Flags the handles a `move` body is about to take as internal.
            #[doc(hidden)]
            pub fn __lithia_move(&self) {
                ::lithia::Readable::__lithia_move_dep(self, false);
            }

            /// Like `__lithia_move`, recorded as a capture its body only reads.
            #[doc(hidden)]
            pub fn __lithia_move_ro(&self) {
                ::lithia::Readable::__lithia_move_dep(self, true);
            }

            /// A field path whose value is this sub-graph.
            #[doc(hidden)]
            pub fn __lithia_is_handle(&self) -> bool {
                true
            }

            /// Records the host-node and its sub-nodes as ones a body reaching them by a field path may write.
            #[doc(hidden)]
            pub fn __lithia_field(&self) {
                ::lithia::__private::field_of(&self.__lithia_host);
                #(::lithia::__private::field_of(&self.#names);)*
            }
        }

        #cfgs
        #generic ::lithia::__private::Sealed for #path<#k> {}

        #cfgs
        #[diagnostic::do_not_recommend]
        #generic ::lithia::__private::OwnedHandle for #path<#k> {
            type Handle = Self;

            fn __lithia_owned(self) -> Self {
                self
            }
        }

        #cfgs
        #generic ::lithia::Readable for #path<#k>
        where
            #readable
        {
            type Value = #value;

            #[track_caller]
            fn get(&self) -> ::lithia::Ref<#value> {
                ::lithia::Readable::get(&self.__lithia_host)
            }

            fn try_get(&self) -> ::core::result::Result<::lithia::Ref<#value>, ::lithia::Ghosted> {
                ::lithia::Readable::try_get(&self.__lithia_host)
            }

            fn changes(&self) -> ::lithia::Changes<#value> {
                ::lithia::Readable::changes(&self.__lithia_host)
            }

            fn __lithia_node(&self) -> ::lithia::__private::NodeHandle {
                ::lithia::Readable::__lithia_node(&self.__lithia_host)
            }

            fn __lithia_move_dep(&self, read_only: bool) {
                ::lithia::Readable::__lithia_move_dep(&self.__lithia_host, read_only);
                #(::lithia::Readable::__lithia_move_dep(&self.#names, read_only);)*
            }
        }

        #writable

        #cfgs
        #generic ::lithia::Reflow for #path<#k>
        where
            #host: ::lithia::Reflow,
        {
            fn __lithia_reflow_node(&self) -> ::lithia::__private::NodeHandle {
                ::lithia::Reflow::__lithia_reflow_node(&self.__lithia_host)
            }
        }

        #cfgs
        #generic ::lithia::Dispose for #path<#k>
        where
            #host: ::lithia::Dispose,
        {
            fn __lithia_dispose_node(&self) -> ::lithia::__private::NodeHandle {
                ::lithia::Dispose::__lithia_dispose_node(&self.__lithia_host)
            }
        }

        #cfgs
        #generic ::lithia::__private::HandleId for #path<#k>
        where
            #host: ::lithia::__private::HandleId,
        {
            fn __lithia_node_id(&self) -> ::lithia::__private::NodeId {
                ::lithia::__private::HandleId::__lithia_node_id(&self.__lithia_host)
            }
        }

        #cfgs
        #[allow(dead_code)]
        impl #own {
            /// The sub-graph read-only: each source node as its `Accessor`, nested sub-graphs alike.
            #[must_use = "an accessor dropped at once anchors and lets go of its nodes for nothing"]
            pub fn accessor(&self) -> #path<::lithia::Accessor> {
                #path {
                    __lithia_host: ::lithia::__private::View::accessor_view(&self.__lithia_host),
                    #(#names: ::lithia::__private::View::accessor_view(&self.#names),)*
                }
            }

            /// The sub-graph set-only: each source node as its `Setter`, any other an `Unsettable`.
            #[must_use = "a setter dropped at once anchors and lets go of its nodes for nothing"]
            pub fn setter(&self) -> #path<::lithia::Setter> {
                #path {
                    __lithia_host: ::lithia::__private::View::setter_view(&self.__lithia_host),
                    #(#names: ::lithia::__private::View::setter_view(&self.#names),)*
                }
            }
        }

        #cfgs
        impl ::lithia::__private::View for #own {
            type Accessor = #path<::lithia::Accessor>;
            type Setter = #path<::lithia::Setter>;

            fn accessor_view(&self) -> Self::Accessor {
                self.accessor()
            }

            fn setter_view(&self) -> Self::Setter {
                self.setter()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The messages of the `compile_error!`s in `tokens`, in order.
    fn errors(tokens: TokenStream) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        let trees: Vec<TokenTree> = tokens.into_iter().collect();
        for (at, tree) in trees.iter().enumerate() {
            if let TokenTree::Ident(ident) = tree
                && ident == "compile_error"
                && let Some(TokenTree::Group(group)) = trees.get(at + 2)
            {
                let message: syn::LitStr = syn::parse2(group.stream()).expect("a message");
                found.push(message.value());
            }
        }
        found
    }

    /// The `types!()` of `source` at its first `lithia::types!`, its errors only.
    fn errors_of(source: &str) -> Vec<String> {
        errors(expanded_at(source, 0))
    }

    /// What the `nth` `lithia::types!` call of `source` defines, as if its file were `src/a.rs`.
    fn expanded_at(source: &str, nth: usize) -> TokenStream {
        let sites: FileSites = FileSites::parse(source).expect("the file parses");
        let (line, column): (usize, usize) = source
            .lines()
            .enumerate()
            .flat_map(|(at, text): (usize, &str)| {
                text.match_indices("lithia::types!").map(move |(byte, _): (usize, &str)| (at + 1, byte + 1))
            })
            .nth(nth)
            .expect("a call");
        of_sites(&sites, &[], "src/a.rs", line, column, &TokenStream::new())
    }

    #[test]
    fn without_a_file_types_defines_nothing_and_says_how_rust_analyzer_gives_one() {
        let expanded: TokenStream = expand(TokenStream::new(), None, "src/lib.rs", 1, 1, TokenStream::new());
        assert_eq!(errors(expanded.clone()), [NO_FILE]);
        assert!(!expanded.to_string().contains("struct"));
        assert!(NO_FILE.contains("RUST_ANALYZER_USE_POSTCARD=1") && !NO_FILE.contains("toolchain"));
    }

    #[test]
    fn a_file_not_read_or_a_call_not_found_is_an_error_and_input_is_refused() {
        let absent: std::path::PathBuf =
            std::env::temp_dir().join(format!("lithia-types-absent-{}.rs", std::process::id()));
        assert_eq!(
            errors(expand(TokenStream::new(), Some(&absent), "src/x.rs", 1, 1, TokenStream::new())),
            ["lithia::types!() could not read its file, src/x.rs"]
        );
        let sites: FileSites = FileSites::parse("fn main() {}\n").expect("the file parses");
        let none: TokenStream = TokenStream::new();
        assert!(errors(of_sites(&sites, &[], "src/x.rs", 1, 1, &none))[0].contains("is not where its file has it"));
        // Input that is no attributes is refused, and the file is still read.
        let input: TokenStream = quote!(Pos);
        assert_eq!(
            errors(expand(input, Some(&absent), "src/x.rs", 1, 1, none)),
            [carried::NOT_ATTRIBUTES, "lithia::types!() could not read its file, src/x.rs"]
        );
    }

    #[test]
    fn collisions_name_both_places() {
        let source: &str = "lithia::types!();\n\nstruct Taken;\nmod pos {}\nuse other::{Used, Point as Renamed};\n\nfn a() {\n    \
                            let p: Pos = node!(x: u32 = 1);\n    let q: Pos = node!(y: u32 = 2);\n    \
                            let t: Taken = node!(z: u32 = 3);\n    let n: Pos = node!(1u8);\n    \
                            let r: Rect = node!(inner: node!(w: u32 = 1));\n    let u: Used = node!(2u8);\n    \
                            let v: Renamed = node!(w: 3u8);\n}\n\nfn b() {\n    let s: Spot = node!(size: node!(h: u8 = 2));\n}\n\n\
                            mod rect {}\n";
        let clash = |name: &str, site: &str, verb: &str, item: &str| -> String {
            format!(
                "lithia::types!() generates the type `{name}` for the `node!` at src/a.rs:{site}, whose `let` names \
                 it, and this module {verb} `{name}` at src/a.rs:{item}; rename one of the two"
            )
        };
        assert_eq!(
            errors_of(source),
            [
                "`Pos` names two `node!`s of this module, at src/a.rs:8:18 and at src/a.rs:9:18".to_owned(),
                clash("Taken", "10:20", "declares", "3:8"),
                // A leaf its `let` names takes the name as a sub-graph does.
                "`Pos` names two `node!`s of this module, at src/a.rs:8:18 and at src/a.rs:11:18".to_owned(),
                clash("Used", "13:19", "imports", "5:13"),
                clash("Renamed", "14:22", "imports", "5:28"),
                "`Rect` at src/a.rs:12:19 holds sub-graphs, whose types go in the module `rect`, and this module \
                 declares `rect` at src/a.rs:21:5"
                    .to_owned(),
            ]
        );
        // The types' module takes its name in the module too.
        let module: &str = "lithia::types!();\n\nmod lithia_types {}\n";
        assert_eq!(
            errors_of(module),
            ["this module declares `lithia_types` at src/a.rs:3:5, the module in which lithia::types!() defines its \
              types; rename it"]
        );
    }

    #[test]
    fn a_route_two_sub_graphs_take_is_reported_at_both() {
        let source: &str = "lithia::types!();\n\nimpl From<u32> for Shop {\n    fn from(n: u32) -> Shop { let stock = node!(a: n); \
                            todo!() }\n}\n\nimpl From<u32> for Shop {\n    fn from(n: u32) -> Shop { let stock = node!(a: n); \
                            todo!() }\n}\n";
        assert_eq!(
            errors_of(source),
            ["two sub-graphs of this module take the route `Shop/FromU32/from/stock`, at src/a.rs:4:43 and at \
              src/a.rs:8:43; bind one by another name"]
        );
    }

    #[test]
    fn a_types_call_stands_once_among_its_modules_items() {
        let source: &str = "lithia::types!();\n\nfn f() {\n    lithia::types!();\n}\n\nlithia::types!();\n";
        assert_eq!(errors(expanded_at(source, 0)), Vec::<String>::new());
        assert_eq!(errors(expanded_at(source, 1)), [IN_ITEM]);
        assert_eq!(
            errors(expanded_at(source, 2)),
            ["lithia::types!() stands once in a module, and this module calls it at src/a.rs:1:1 already, which \
              defines the types of all its named sub-graphs"]
        );
    }

    #[test]
    fn names_two_types_define_in_one_module_are_refused() {
        let source: &str = "lithia::types!();\n\nfn a() {\n    let s: HttpServer = node!(x: node!(y: u8 = 1));\n    \
                            let t: HTTPServer = node!(x: node!(y: u8 = 1));\n    let p: Pos = node!(x: node!(y: u8 = 1));\n    \
                            let q: pos = node!(z: u8 = 1);\n    let o: own = node!(x: node!(y: u8 = 1));\n}\n";
        assert_eq!(
            errors_of(source),
            [
                "`http_server` is defined twice in this module: as the module of the types nested in `HttpServer` at \
                 src/a.rs:4:25 and as the module of the types nested in `HTTPServer` at src/a.rs:5:25; name one apart",
                "`pos` is defined twice in this module: as the module of the types nested in `Pos` at src/a.rs:6:18 \
                 and as the type of the sub-graph at src/a.rs:7:18; name one apart",
                "`own` is defined twice in this module: as the type of the sub-graph at src/a.rs:8:18 and as the \
                 module of the types nested in `own` at src/a.rs:8:18; name one apart",
            ]
        );
        let defined: String = expanded_at(source, 0).to_string();
        assert!(defined.contains("struct HttpServer") && defined.contains("struct Pos"), "{defined}");
        assert!(!defined.contains("struct HTTPServer") && !defined.contains("struct pos"), "{defined}");
    }

    #[test]
    fn nested_types_without_a_name_of_their_own_are_refused() {
        let source: &str = "lithia::types!();\n\nfn a() {\n    let p: Pos = node!(a_b: node!(x: u8 = 1), a__b: \
                            node!(x: u8 = 1), _x: node!(y: u8 = 1), x: node!(y: u8 = 1), self_: node!(z: u8 = 1));\n}\n";
        assert_eq!(
            errors_of(source),
            [
                "the sub-graph `self_` of `Pos` at src/a.rs:4:18 has no type of its own: `self_` is `Self` in \
                 PascalCase, which Rust reserves; name the field apart",
                "`pos::AB` is defined twice in `Pos` at src/a.rs:4:18: as the type of the sub-graph `a_b` and as the \
                 type of the sub-graph `a__b`; name one of the fields apart",
                "`pos::X` is defined twice in `Pos` at src/a.rs:4:18: as the type of the sub-graph `_x` and as the \
                 type of the sub-graph `x`; name one of the fields apart",
            ]
        );
        assert!(!expanded_at(source, 0).to_string().contains("struct"));
    }

    #[test]
    fn a_types_items_bring_into_scope_are_refused_with_their_items() {
        let source: &str = "lithia::types!();\n\nfn make<T: Clone>(t: T) {\n    struct Local;\n    let p: Pos = \
                            node!(x: Vec<T> = vec![t], y: Local = Local, z: u32 = 1);\n}\n\nimpl<U> Wrap<U> {\n    fn new() \
                            { let q: Q = node!(|n|: Self (a: u8) { emit { a: 1 }; todo!() }); }\n}\n";
        let tail: &str = "cannot name: lithia::types!() defines it among its module's items";
        assert_eq!(
            errors_of(source),
            [
                format!("`T` is a parameter of `fn make`, which `Pos` at src/a.rs:5:18 {tail}"),
                format!("`Local` is declared inside `fn make`, which `Pos` at src/a.rs:5:18 {tail}"),
                format!("`Self` is the self type of `impl Wrap<U>`, which `Q` at src/a.rs:9:27 {tail}"),
            ]
        );
        assert!(!expanded_at(source, 0).to_string().contains("struct"));
    }

    #[test]
    fn types_and_visibilities_are_spelled_for_the_types_module_inside_the_site_module() {
        let ty = |src: &str| -> String {
            rebased(syn::parse_str::<Type>(src).expect("a type")).to_token_stream().to_string().replace(' ', "")
        };
        assert_eq!(ty("self::Own"), "super::Own");
        assert_eq!(ty("Vec<super::Label>"), "Vec<super::super::Label>");
        assert_eq!(ty("[u8; self::N]"), "[u8;super::N]");
        assert_eq!(ty("<T as self::Tr>::Item"), "<Tassuper::Tr>::Item");
        assert_eq!(
            (ty("crate::a::B"), ty("::std::string::String"), ty("Label")),
            ("crate::a::B".to_owned(), "::std::string::String".to_owned(), "Label".to_owned())
        );
        let vis = |src: &str| -> String {
            rebased_vis(&syn::parse_str::<Visibility>(src).expect("a visibility")).to_string().replace(' ', "")
        };
        let spelled: Vec<String> =
            ["", "pub", "pub(crate)", "pub(self)", "pub(super)", "pub(in crate::a)", "pub(in super::a)"]
                .map(vis)
                .to_vec();
        let expected: [&str; 7] = [
            "pub(super)",
            "pub",
            "pub(crate)",
            "pub(insuper)",
            "pub(insuper::super)",
            "pub(incrate::a)",
            "pub(insuper::super::a)",
        ];
        assert_eq!(spelled, expected);
    }

    #[test]
    fn a_named_leaf_is_an_alias_of_its_handle_in_each_kind() {
        let source: &str = "lithia::types!();\n\nfn a(n: SourceNode<u32>, p: Pos) {\n    let b: Bar = node!(5u32);\n    \
                            let d: Doubled = node!(|n|: Vec<K> { Vec::new() });\n    let s: Seen = node!(n.accessor());\n    \
                            let u: Unknown = node!(5);\n}\n";
        let defined: String = expanded_at(source, 0).to_string().replace(' ', "");
        assert!(defined.contains("pubtypeBar<K=::lithia::Own>=<Kas::lithia::Kind>::Source<u32>;"), "{defined}");
        assert!(
            defined.contains("pubtypeDoubled<Kind=::lithia::Own>=<Kindas::lithia::Kind>::Derived<Vec<K>>;"),
            "{defined}"
        );
        assert!(defined.contains("pubtypeSeen<K=::lithia::Own>=<Kas::lithia::Kind>::Accessor<u32>;"), "{defined}");
        // A leaf whose value says no type is defined with the stand-in, which its `node!` reports.
        assert!(
            defined
                .contains("pubtypeUnknown<K=::lithia::Own>=<Kas::lithia::Kind>::Source<::lithia::__private::Untyped>;")
        );
        assert!(defined.contains("modlithia_types{#[allow(unused_imports)]usesuper::*;"), "{defined}");
        assert!(defined.contains("pubuseself::lithia_types::*;"), "{defined}");
    }

    #[test]
    fn the_kind_parameter_is_named_apart_from_the_types_spelled() {
        let layout = |src: &str| -> TokenStream {
            spelled(&syn::parse_str::<NodeInput>(src).expect("parses").layout().expect("a sub-graph"))
        };
        assert_eq!(kind_param(layout("a: u32 = 1")), "K");
        assert_eq!(kind_param(layout("a: Vec<K> = v")), "Kind");
        assert_eq!(kind_param(layout("a: u8 = 1, b: node!(c: Kind = k)")), "K");
        assert_eq!(kind_param(layout("a: K = 1, b: node!(c: Kind = k, d: KindOf = d)")), "__LithiaKind");
    }

    #[test]
    fn only_a_host_node_of_another_type_than_unit_is_display() {
        let source: &str = "lithia::types!();\n\nfn a(n: SourceNode<u32>) {\n    let r: Rect = node!(w: u32 = 1);\n    \
                            let t: Till = node!(|n|: u32 (c: u32) { emit { c: 1 }; 1 });\n    \
                            let u: Unit = node!(|n|: () (c: u32) { emit { c: 1 }; });\n}\n";
        let defined: String = expanded_at(source, 0).to_string().replace(' ', "");
        // A `Display` that never applies would still conflict with a user's own (spec §4.3).
        let display =
            |name: &str| -> bool { defined.contains(&format!("::core::fmt::Displayforself::lithia_types::{name}<")) };
        assert_eq!((display("Rect"), display("Till"), display("Unit")), (false, true, false), "{defined}");
    }

    #[test]
    fn a_field_of_another_modules_named_type_is_held_by_its_path_in_the_kind() {
        let source: &str = "lithia::types!();\n\nmod other {\n    lithia::types!();\n    fn e() {\n        \
                            let e: Elsewhere = node!(a: u8 = 1);\n        let l: Level = node!(2u16);\n    }\n}\n\n\
                            fn h(m: other::Elsewhere) {\n    let h: Holds = node!(m: m, s: super::x::Y = y(), l: other::Level = l());\n}\n";
        let defined: String = expanded_at(source, 0).to_string().replace(' ', "");
        // In the types' module a path is written one module up; `other` reaches it through the module's glob.
        assert!(defined.contains("pub(super)m:K::Graph<other::Elsewhere<K>>,"), "{defined}");
        assert!(defined.contains("pub(super)l:K::Source<u16>,"), "{defined}");
        assert!(defined.contains("pub(super)s:K::Source<super::super::x::Y>,"), "{defined}");
    }

    #[test]
    fn every_field_is_held_by_a_path_that_starts_with_the_kind_which_derives_bound() {
        let source: &str = "lithia::types!();\n\nfn a() {\n    let size: Size = node!(w: 1u8);\n    \
                            let p: Pos = node!(x: u32 = 1, d: u8 = |x| 2, n: node!(w: u16 = 3), s: size);\n}\n";
        let defined: String = expanded_at(source, 0).to_string().replace(' ', "");
        assert!(defined.contains("pub(super)__lithia_host:K::Source<()>,"), "{defined}");
        assert!(defined.contains("pub(super)x:K::Source<u32>,"), "{defined}");
        assert!(defined.contains("pub(super)d:K::Derived<u8>,"), "{defined}");
        assert!(defined.contains("pub(super)n:K::Graph<__lithia_Pos__N<K>>,"), "{defined}");
        assert!(defined.contains("pub(super)s:K::Graph<Size<K>>,"), "{defined}");
        // The impls outside the types' module spell them alike, by its path.
        let cloned = |field: &str| -> bool { defined.contains(&format!("{field}:::core::clone::Clone,")) };
        assert!(cloned("K::Graph<self::lithia_types::__lithia_Pos__N<K>>"), "{defined}");
        assert!(cloned("K::Graph<self::lithia_types::Size<K>>"), "{defined}");
    }

    #[test]
    fn attributes_given_and_the_ecosystems_go_on_every_struct_and_no_alias() {
        let source: &str = "lithia::types!(#[derive(PartialEq, Debug)]);\n\nfn a() {\n    \
                            let p: Pos = node!(x: u32 = 1, n: node!(w: u16 = 3, i: node!(v: u8 = 4)));\n    \
                            let b: Bar = node!(5u32);\n}\n";
        let file: std::path::PathBuf =
            std::env::temp_dir().join(format!("lithia-types-attributes-{}.rs", std::process::id()));
        std::fs::write(&file, source).expect("written");
        let manifest: &str = "[dependencies]\nschema = { package = \"linbo\", version = \"0.1\", optional = true }\n";
        let found: Vec<lithia_ecosystem::Attribute> = lithia_ecosystem::attributes(manifest, None).expect("TOML");
        let given: TokenStream = quote!(#[derive(PartialEq, Debug)]);
        let expanded: TokenStream = expand(given, Some(&file), "src/a.rs", 1, 1, carried::ecosystem(&found));
        let _ = std::fs::remove_file(&file);
        let defined: String = expanded.to_string().replace(' ', "");
        let carried: &str = "#[allow(dead_code)]#[derive(PartialEq)]\
                             #[cfg_attr(feature=\"schema\",derive(::schema::Schema))]pubstruct";
        for name in ["Pos<", "__lithia_Pos__N<", "__lithia_Pos__N_I<"] {
            assert!(defined.contains(&format!("{carried}{name}")), "{name} in {defined}");
        }
        assert_eq!(defined.matches("derive(PartialEq)").count(), 3, "{defined}");
        assert!(defined.contains("pubtypeBar<K=::lithia::Own>=<Kas::lithia::Kind>::Source<u32>;"), "{defined}");
        assert!(!defined.contains("derive(PartialEq)]pubtype"), "{defined}");
    }
}
