// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `lithia::types!()`: the types of a module's named sub-graphs and leaves, read from its file (spec §3.7, §4.3).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use proc_macro2::{Literal, Span, TokenStream};
use quote::{ToTokens, format_ident, quote};
use syn::ext::IdentExt;
use syn::visit::{self, Visit};
use syn::visit_mut::{self, VisitMut};
use syn::{Ident, Type, Visibility};

use lithia_ecosystem::View;
use lithia_parsing::{
    Collision, Declaration, FileSites, Handle, Inferred, Layout, Local, LocalKind, Looked, Named, Naming, NodeInput,
    NotFound, Placement, Position, Rival, Role, Site, Sub, TRAIT_SUFFIX, VIEW_SUFFIXES, built_together, included,
    module_name, nested_name, sites_of,
};

use crate::carried::{self, Carried, VIEWS};
use crate::node::TYPES_MODULE;

/// Why `types!()` defines nothing where it is given no file, and how rust-analyzer gives it one.
pub(crate) const NO_FILE: &str = "lithia::types!() reads its module's file for the sub-graphs it names, and was \
     given no file: rust-analyzer gives a macro its file only under its postcard protocol, with \
     `RUST_ANALYZER_USE_POSTCARD=1` in its environment (in VS Code, `\"rust-analyzer.server.extraEnv\": \
     { \"RUST_ANALYZER_USE_POSTCARD\": \"1\" }`); rustc always gives it, so builds are unaffected";

/// Why a `types!()` inside an item defines nothing.
const IN_ITEM: &str = "lithia::types!() stands among its module's items, not inside a function, impl, trait or \
                       `const`: the types it defines are its module's";

/// Expands `types!(…)` at `line` and `column` of `file`, shown as `shown`: its input is the attributes for the views
/// they name, put before `ecosystem`'s, which the crate's dependencies ask for (spec §4.3).
pub(crate) fn expand(
    input: TokenStream,
    file: Option<&Path>,
    shown: &str,
    line: usize,
    column: usize,
    ecosystem: &Carried,
) -> TokenStream {
    let (mut attributes, mut out): (Carried, TokenStream) = carried::given(input);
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

/// The types of the module of the `types!()` call at `line` and `column` of `sites` and of its included files, `inner`,
/// each view's carrying its `attributes`; an error for each name taken twice and type not defined.
pub(crate) fn of_sites(
    sites: &FileSites,
    inner: &[(String, Arc<FileSites>)],
    shown: &str,
    line: usize,
    column: usize,
    attributes: &Carried,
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
    let mut collisions: Vec<(Collision, &str, &FileSites)> =
        collisions.into_iter().map(|collision: Collision| (collision, shown, sites)).collect();
    for (file, included) in inner {
        named.extend(included.module_named(&[]).into_iter().map(|site: Site| (site, file.as_str())));
        let found = |c: &Collision| -> (Collision, &str, &FileSites) { (c.clone(), file.as_str(), included) };
        collisions.extend(included.module_collisions(&[]).iter().map(found));
    }
    for (Collision { name, site, rival }, file, owner) in &collisions {
        let at = |position: Position| -> String { format!("{file}:{}:{}", position.line, position.column) };
        // How the `let` or return type of the site at a position names the type taken, `Pos` or one of its views'.
        let names = |position: Position| -> String {
            match owner.named_at(position) {
                Some(own) if own != name => format!("`{own}`"),
                _ => "it".to_owned(),
            }
        };
        let clash = |site: Position, verb: &str, item: Position| -> String {
            // The module's own alias or import of the site's name says what it is and how to mend it (spec §4.6).
            let named: Option<Named> =
                owner.locate(site.line, site.column).ok().and_then(|found: Site| Naming::of(owner, &found).named);
            let subject: String = format!("the `node!` at {}", at(site));
            if let Some(message) = named.as_ref().and_then(|named: &Named| named.declared_here(&subject, &at)) {
                return message;
            }
            // An item is said with what it is, "the struct `Pos`"; an import as its name.
            let kind: String = match owner.declaration_at(item) {
                Some(declaration @ (Declaration::Alias(_) | Declaration::Item(_))) => {
                    format!("{} ", declaration.what())
                }
                _ => String::new(),
            };
            format!(
                "lithia::types!() generates the type `{name}` for the `node!` at {}, whose {} names {}, and this \
                 module {verb} {kind}`{name}` at {}; rename one of the two",
                at(site),
                owner.namer_at(site),
                names(site),
                at(item)
            )
        };
        let alike = |position: Position| -> bool { owner.named_at(position) == Some(name.as_str()) };
        let message: String = match rival {
            Rival::Site(earlier) if alike(*earlier) && alike(*site) => {
                format!("`{name}` names two `node!`s of this module, at {} and at {}", at(*earlier), at(*site))
            }
            Rival::Site(earlier) => format!(
                "lithia::types!() generates the type `{name}` for two `node!`s of this module: at {}, whose {} names \
                 {}, and at {}, whose {} names {}; name one of the two apart",
                at(*earlier),
                owner.namer_at(*earlier),
                names(*earlier),
                at(*site),
                owner.namer_at(*site),
                names(*site)
            ),
            Rival::Item(item) => clash(*site, "declares", *item),
            Rival::Import(item) => clash(*site, "imports", *item),
            Rival::Path(earlier) => format!(
                "two sub-graphs of this module take the node path `{name}`, at {} and at {}; bind one by another name",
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
        refusals.extend(view_refusals(&layout, &name, &name, &place));
        let mut names: Vec<Defined> = VIEWS
            .into_iter()
            .map(|view: View| Defined {
                name: format!("{name}{}", suffix(view)),
                cfgs: site.cfgs.clone(),
                what: format!("{} the sub-graph at {place}", view_what(view)),
            })
            .collect();
        let what: String = format!("the trait of the sub-graph at {place}");
        names.push(Defined { name: format!("{name}{TRAIT_SUFFIX}"), cfgs: site.cfgs.clone(), what });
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
        let context: Context<'_> = Context { cfgs: &cfgs_of(site), attributes, site: site.position };
        let ident: Ident = Ident::new(&name, Span::call_site());
        let tree: Tree<'_> = Tree { ident: &ident, chain: vec![name.clone()], shown: name.clone(), depth: 0 };
        let module: TokenStream = define(&layout, &tree, &site.path(), &context, &mut items, &mut impls);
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

/// The aliases a named leaf's `let` names, `pub type Bar = ::lithia::SourceNode<u32>;` and its views', `BarAccessor`,
/// `BarSetter` and `BarDto`, defined in the types' module; errors go to `out`, and its names to `defined` (spec §4.3).
fn leaf(site: &Site, place: &str, defined: &mut Vec<Defined>, out: &mut TokenStream) -> Option<TokenStream> {
    let name: String = site.name();
    let found: Option<&Inferred> = site.inferred.iter().find(|leaf: &&Inferred| leaf.path.is_empty());
    let ty: Option<Type> =
        found.and_then(|leaf: &Inferred| leaf.ty.as_deref()).and_then(|ty: &str| syn::parse_str::<Type>(ty).ok());
    let names: Vec<Defined> = VIEWS
        .into_iter()
        .map(|view: View| Defined {
            name: format!("{name}{}", suffix(view)),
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
    let ident: Ident = Ident::new(&name, Span::call_site());
    // A type the file does not say is the stand-in, which the leaf's `node!` reports at its value.
    let value: TokenStream = untyped(ty.map(rebased).as_ref());
    let held: Held = match found.map(|leaf: &Inferred| &leaf.handle) {
        Some(Handle::Named(graph)) => Held::Named(syn::parse_str(graph).ok()?),
        Some(Handle::Derived) => Held::Node(Role::Derived, value),
        Some(Handle::Accessor) => Held::Node(Role::Accessor, value),
        Some(Handle::Source) | None => Held::Node(Role::Source, value),
    };
    let cfgs: TokenStream = cfgs_of(site);
    let aliases: Vec<TokenStream> = VIEWS
        .into_iter()
        .map(|view: View| {
            let alias: Ident = suffixed(&ident, suffix(view));
            let doc: String = match view {
                View::Own => format!(
                    "A named node's handle, as its `node!` makes it; `{ident}Accessor` and `{ident}Setter` are its \
                     views, and `{ident}Dto` its value."
                ),
                View::Accessor => format!("The read-only view of `{ident}`, as `accessor()` gives it."),
                View::Setter => format!("The set-only view of `{ident}`, as `setter()` gives it."),
                View::Dto => format!("The value of `{ident}`, its node's type."),
            };
            let handle: TokenStream = held.ty(view, &TokenStream::new(), true);
            quote! {
                #[doc = #doc]
                #cfgs
                #[allow(dead_code)]
                pub type #alias = #handle;
            }
        })
        .collect();
    Some(quote!(#(#aliases)*))
}

/// The name of `view`'s struct after its type's, `Pos`: none for its own, `Accessor`, `Setter` or `Dto`.
fn suffix(view: View) -> &'static str {
    match view {
        View::Own => "",
        View::Accessor => VIEW_SUFFIXES[0],
        View::Setter => VIEW_SUFFIXES[1],
        View::Dto => VIEW_SUFFIXES[2],
    }
}

/// `ident` followed by `suffix`: `Pos` and `Dto` give `PosDto`.
fn suffixed(ident: &Ident, suffix: &str) -> Ident {
    match suffix {
        "" => ident.clone(),
        _ => format_ident!("{}{}", ident, suffix),
    }
}

/// What `view` is of a named type, for a message: "the type of", "the read-only view of".
fn view_what(view: View) -> &'static str {
    match view {
        View::Own => "the type of",
        View::Accessor => "the read-only view of",
        View::Setter => "the set-only view of",
        View::Dto => "the values of",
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
/// a field with no name in PascalCase, or two names alike in one module, its views' and trait's included.
fn nested_refusals(layout: &Layout, path: &str, name: &str, place: &str) -> Vec<String> {
    let mut refusals: Vec<String> = Vec::new();
    let module: String = module_name(path.rsplit("::").next().unwrap_or(path)).unraw().to_string();
    let prefix: String = match path.rsplit_once("::") {
        Some((outer, _)) => format!("{outer}::{module}"),
        None => module.clone(),
    };
    // Each name the module takes, what takes it, and the type it is of a view or the trait of, if it is.
    let mut names: Vec<(String, String, Option<String>)> = Vec::new();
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
        let of: Option<String> = Some(nested.to_string());
        for view in VIEWS {
            let what: String = format!("{} the sub-graph `{field}`", view_what(view));
            let of: Option<String> = of.clone().filter(|_: &String| view != View::Own);
            names.push((format!("{nested}{}", suffix(view)), what, of));
        }
        names.push((format!("{nested}{TRAIT_SUFFIX}"), format!("the trait of the sub-graph `{field}`"), of));
        if has_graphs(inner) {
            let nested_module: String = module_name(&nested.to_string()).unraw().to_string();
            names.push((nested_module, format!("the module of the types nested in the sub-graph `{field}`"), None));
        }
        refusals.extend(nested_refusals(inner, &format!("{prefix}::{nested}"), name, place));
    }
    for (at, (nested, what, of)) in names.iter().enumerate() {
        // Two fields whose types coincide have views and traits that do too, which go without saying.
        let earlier = |(earlier, _, other): &&(String, String, Option<String>)| -> bool {
            earlier == nested && !(of.is_some() && of == other)
        };
        if let Some((_, first, _)) = names[..at].iter().find(earlier) {
            refusals.push(format!(
                "`{prefix}::{nested}` is defined twice in `{name}` at {place}: as {first} and as {what}; name one of \
                 the fields apart"
            ));
        }
    }
    refusals
}

/// Why the traits of `layout`, the type `path` of the site `name`, and of its nested types cannot name their `pub`
/// sub-nodes: one empty or `Self` in PascalCase, or two alike, but those `nested_refusals` reports (spec §4.3).
fn view_refusals(layout: &Layout, path: &str, name: &str, place: &str) -> Vec<String> {
    let mut refusals: Vec<String> = Vec::new();
    let shown: String = format!("{path}{TRAIT_SUFFIX}");
    // Each `pub` sub-node's associated type, and whether it is a nested sub-graph's, whose type is that name too.
    let mut taken: Vec<(String, Ident, bool)> = Vec::new();
    for sub in layout.subs.iter().filter(|sub: &&Sub| matches!(sub.vis, Visibility::Public(_))) {
        let field: Ident = sub.name.unraw();
        match nested_name(&sub.name) {
            Ok(assoc) => taken.push((assoc.to_string(), field, sub.nested.is_some())),
            Err(_) if sub.nested.is_some() => {}
            Err(why) => refusals.push(format!(
                "the `pub` sub-node `{field}` of `{name}` at {place} has no associated type in `{shown}`: {why}; name \
                 the field apart"
            )),
        }
    }
    for (at, (assoc, field, nested)) in taken.iter().enumerate() {
        let earlier = |(other, _, other_nested): &&(String, Ident, bool)| -> bool {
            other == assoc && !(*nested && *other_nested)
        };
        if let Some((_, first, _)) = taken[..at].iter().find(earlier) {
            refusals.push(format!(
                "`{shown}` takes the associated type `{assoc}` twice in `{name}` at {place}: for the `pub` sub-nodes \
                 `{first}` and `{field}`; name one of the fields apart"
            ));
        }
    }
    let module: String = module_name(path.rsplit("::").next().unwrap_or(path)).unraw().to_string();
    let prefix: String = match path.rsplit_once("::") {
        Some((outer, _)) => format!("{outer}::{module}"),
        None => module,
    };
    for sub in &layout.subs {
        if let (Some(inner), Ok(nested)) = (&sub.nested, nested_name(&sub.name)) {
            refusals.extend(view_refusals(inner, &format!("{prefix}::{nested}"), name, place));
        }
    }
    refusals
}

/// What every item of one named site's types carries: its `cfg`s, the attributes on each view's structs, its call.
struct Context<'a> {
    cfgs: &'a TokenStream,
    attributes: &'a Carried,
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

/// `super::super::…`, `depth` times.
fn supers(depth: usize) -> TokenStream {
    let supers: Vec<TokenStream> = (0..depth).map(|_: usize| quote!(super)).collect();
    quote!(#(#supers)::*)
}

/// What a sub-node of `role` holding `value` is in `view`: its handle in a view of handles, its value in the values'
/// view (spec §3.3). A nested sub-graph, `Role::Graph`, without a layout of its own is held as a source node.
fn held(role: &Role, view: View, value: &TokenStream) -> TokenStream {
    match (view, role) {
        (View::Dto, _) => value.clone(),
        (View::Own | View::Accessor, Role::Derived) => quote!(::lithia::DerivedNode<#value>),
        (View::Own, Role::Accessor) | (View::Accessor, _) => quote!(::lithia::Accessor<#value>),
        (View::Own, _) => quote!(::lithia::SourceNode<#value>),
        (View::Setter, Role::Derived | Role::Accessor) => quote!(::lithia::Unsettable<#value>),
        (View::Setter, _) => quote!(::lithia::Setter<#value>),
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
enum Held {
    /// A nested sub-graph, by its hidden name.
    Nested(Ident),
    /// Another site's named sub-graph, by its path from the site's module.
    Named(syn::Path),
    /// A node, by its role, and its value's type as spelled where it is used.
    Node(Role, TokenStream),
}

impl Held {
    /// What `view` holds of it, `types` being the types' module's path, spelled `inside` that module or not.
    fn ty(&self, view: View, types: &TokenStream, inside: bool) -> TokenStream {
        match self {
            Held::Nested(hidden) => {
                let ident: Ident = suffixed(hidden, suffix(view));
                quote!(#types #ident)
            }
            Held::Named(path) => named_path(path, suffix(view), types, inside),
            Held::Node(role, value) => held(role, view, value),
        }
    }

    /// The trait a view's type of it implements, for a sub-graph, as the types' module spells it.
    fn bound(&self) -> Option<TokenStream> {
        match self {
            Held::Nested(hidden) => {
                let ident: Ident = suffixed(hidden, TRAIT_SUFFIX);
                Some(quote!(#ident))
            }
            Held::Named(path) => Some(named_path(path, TRAIT_SUFFIX, &TokenStream::new(), true)),
            Held::Node(..) => None,
        }
    }
}

/// One sub-node of a named type: how it is written, and what it is as the types' module and the site's module spell it.
struct Field<'a> {
    sub: &'a Sub,
    inside: Held,
    outside: Held,
}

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
    fn of(role: &Role, view: View) -> Option<Host> {
        let derived: bool = matches!(role, Role::Derived);
        match view {
            View::Own if derived => Some(Host::Derived),
            View::Own => Some(Host::Source),
            View::Accessor if derived => Some(Host::Derived),
            View::Accessor => Some(Host::Accessor),
            View::Setter if derived => Some(Host::Unsettable),
            View::Setter => Some(Host::Setter),
            View::Dto => None,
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

    /// Whether it is a node's own handle, which `scoped`, `Dispose` and its own operations take.
    fn node(self) -> bool {
        matches!(self, Host::Source | Host::Derived)
    }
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

/// Defines `tree`'s type, views and trait, and those nested in it under hidden names, in `items`, their impls in
/// `impls`; returns the module that re-exports the nested ones, `pub mod pos { pub use … as Size; }`.
fn define(
    layout: &Layout,
    tree: &Tree<'_>,
    node_path: &str,
    context: &Context<'_>,
    items: &mut TokenStream,
    impls: &mut TokenStream,
) -> TokenStream {
    let Context { cfgs, attributes, .. }: &Context<'_> = context;
    let Tree { ident, chain, shown, depth }: &Tree<'_> = tree;
    let last: &String = chain.last().unwrap_or(&chain[0]);
    let module: Ident = module_name(last);
    let up: TokenStream = supers(depth + 1);
    let (here, types): (TokenStream, TokenStream) = (TokenStream::new(), types_path());
    let mut reexports: Vec<TokenStream> = Vec::new();
    let mut fields: Vec<Field<'_>> = Vec::new();
    for sub in &layout.subs {
        let inner: Option<(&Layout, Ident)> = sub.nested.as_ref().zip(nested_name(&sub.name).ok());
        let (inside, outside): (Held, Held) = match inner {
            Some((inner, nested)) => {
                let mut inner_chain: Vec<String> = chain.clone();
                inner_chain.push(nested.to_string());
                let inner_ident: Ident = hidden(&inner_chain);
                let inner_shown: String = match shown.rsplit_once("::") {
                    Some((outer, _)) => format!("{outer}::{module}::{nested}"),
                    None => format!("{module}::{nested}"),
                };
                let inner_path: String = format!("{node_path}.{}", sub.name.unraw());
                let inner_tree: Tree<'_> =
                    Tree { ident: &inner_ident, chain: inner_chain, shown: inner_shown, depth: depth + 1 };
                let inner_module: TokenStream = define(inner, &inner_tree, &inner_path, context, items, impls);
                // A nested type, its views and its trait are named in its module by re-exports (spec §4.3).
                for suffix in VIEWS.map(suffix).into_iter().chain([TRAIT_SUFFIX]) {
                    let (hidden, named): (Ident, Ident) = (suffixed(&inner_ident, suffix), suffixed(&nested, suffix));
                    reexports.push(quote!(#[doc(inline)] pub use #up::#hidden as #named;));
                }
                reexports.push(inner_module);
                (Held::Nested(inner_ident.clone()), Held::Nested(inner_ident))
            }
            None => match &sub.role {
                Role::Named(path) => (Held::Named(path.clone()), Held::Named(path.clone())),
                role => {
                    let rebased_ty: Option<Type> = sub.ty.clone().map(rebased);
                    let inside: Held = Held::Node(role.clone(), untyped(rebased_ty.as_ref()));
                    (inside, Held::Node(role.clone(), untyped(sub.ty.as_ref())))
                }
            },
        };
        fields.push(Field { sub, inside, outside });
    }
    let name: &str = shown.rsplit("::").next().unwrap_or(shown);
    let host_ty: TokenStream = rebased(layout.host_ty.clone()).to_token_stream();
    // A nested type is defined beside the outer one, so the types it spells resolve as the site's do, and is
    // named in its module by a re-export (spec §4.3).
    let hidden_attrs: TokenStream =
        if *depth == 0 { TokenStream::new() } else { quote!(#[doc(hidden)] #[allow(non_camel_case_types)]) };
    for view in VIEWS {
        let view_ident: Ident = suffixed(ident, suffix(view));
        let doc: String = match view {
            View::Own => format!(
                "A named sub-graph: its host-node and sub-nodes, as the `node!` that names it makes them. \
                 `{name}Accessor` and `{name}Setter` are its views, `{name}Dto` holds its `pub` sub-nodes' values, \
                 and `{name}{TRAIT_SUFFIX}` is what each of them has."
            ),
            View::Accessor => format!(
                "The read-only view of `{name}`, which its `accessor()` gives: each source node as its `Accessor`, \
                 every other handle as it is."
            ),
            View::Setter => format!(
                "The set-only view of `{name}`, which its `setter()` gives: each source node as its `Setter`, any \
                 other an `Unsettable`."
            ),
            View::Dto => format!(
                "The values of `{name}`'s `pub` sub-nodes, each of its sub-node's type: plain data, which lithia \
                 neither fills from a sub-graph nor writes back."
            ),
        };
        // The values' view holds no host-node's value, which has no visibility of its own (spec §4.3). The views
        // that read hold the host-node as their reserved sub-node `node`; the set-only one, which reads nothing, in a
        // hidden field (spec §3.3).
        let host: TokenStream = match view {
            View::Dto => TokenStream::new(),
            View::Own | View::Accessor => quote! {
                #[doc = "The host-node, the type's reserved sub-node: its site and its own value."]
                pub node: ::lithia::NodeOf<#view_ident>,
            },
            View::Setter => {
                let handle: TokenStream = held(&layout.host, view, &host_ty);
                quote!(pub(super) __lithia_host: #handle,)
            }
        };
        // The values' view holds only `pub` sub-nodes, a nested sub-graph's with all it holds (spec §4.3).
        let public =
            |field: &&Field<'_>| -> bool { view != View::Dto || matches!(field.sub.vis, Visibility::Public(_)) };
        let view_fields: Vec<TokenStream> = fields
            .iter()
            .filter(public)
            .map(|Field { sub, inside, .. }: &Field<'_>| {
                let (field, nested): (Ident, bool) = (sub.name.unraw(), matches!(inside, Held::Nested(_)));
                let doc: String = match (view, nested) {
                    (View::Dto, true) => format!("The values of the sub-graph `{field}`."),
                    (View::Dto, false) => format!("The value of the sub-node `{field}`."),
                    (_, true) => format!("The sub-graph `{field}`."),
                    (_, false) => format!("The sub-node `{field}`."),
                };
                let (vis, sub_name, ty): (TokenStream, &Ident, TokenStream) =
                    (rebased_vis(&sub.vis), &sub.name, inside.ty(view, &here, true));
                quote!(#[doc = #doc] #vis #sub_name: #ty,)
            })
            .collect();
        let carried: &TokenStream = attributes.on(view);
        items.extend(quote! {
            #[doc = #doc]
            #cfgs
            #hidden_attrs
            #[allow(dead_code)]
            #carried
            pub struct #view_ident {
                #host
                #(#view_fields)*
            }
        });
    }
    items.extend(view_trait(ident, name, &fields, cfgs, &hidden_attrs));
    let path = |view: View| -> TokenStream {
        let view_ident: Ident = suffixed(ident, suffix(view));
        quote!(#types #view_ident)
    };
    let trait_ident: Ident = suffixed(ident, TRAIT_SUFFIX);
    let view_trait: TokenStream = quote!(#types #trait_ident);
    for view in VIEWS {
        impls.extend(impls_of(layout, view, &path, &view_trait, shown, node_path, &fields, context));
    }
    if reexports.is_empty() {
        return TokenStream::new();
    }
    let module_doc: String = format!("The types of the sub-graphs nested in `{name}`, their views and their traits.");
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

/// The trait every view of the named type `ident`, shown as `name`, implements: an associated type and a getter for
/// each `pub` sub-node, as each view holds it; a nested sub-graph's bound by its own trait (spec §4.3).
fn view_trait(
    ident: &Ident,
    name: &str,
    fields: &[Field<'_>],
    cfgs: &TokenStream,
    hidden_attrs: &TokenStream,
) -> TokenStream {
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
            let what: &str = if matches!(inside, Held::Nested(_)) { "sub-graph" } else { "sub-node" };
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
        pub trait #trait_ident: ::lithia::Views + ::lithia::Generated {
            #(#members)*
        }
    }
}

/// The hook a crate of lithia's ecosystem reads a view of handles `this` by: each `pub` subtle shown to a visitor
/// by its path, role and handle, a nested or named sub-graph's under its field's name (spec §4.3).
fn subtles_of(fields: &[Field<'_>], this: &TokenStream, cfgs: &TokenStream) -> TokenStream {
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
                        ::lithia::__private::SubtleHandle::visit_handle(
                            &self.#name,
                            __lithia_path,
                            ::lithia::__private::SubtleRole::#role,
                            __lithia_visitor,
                        )
                    }
                }
                Held::Nested(_) | Held::Named(_) => quote! {
                    ::lithia::__private::Subtles::visit_subtles_at(&self.#name, __lithia_path, __lithia_visitor)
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
        impl ::lithia::__private::Subtles for #this {
            fn visit_subtles_at<__V: ::lithia::__private::SubtleVisitor>(
                &self,
                __lithia_path: &mut ::std::vec::Vec<&'static str>,
                __lithia_visitor: &mut __V,
            ) {
                #(#visits)*
            }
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

/// The impls of a named type's `view`, `path` naming each view's struct: its link to the others, its `view_trait`,
/// and for a view of handles the operations of its host-node's handle (spec §4.3).
#[allow(clippy::too_many_arguments)]
fn impls_of(
    layout: &Layout,
    view: View,
    path: &dyn Fn(View) -> TokenStream,
    view_trait: &TokenStream,
    shown: &str,
    node_path: &str,
    fields: &[Field<'_>],
    context: &Context<'_>,
) -> TokenStream {
    let Context { cfgs, site, .. }: &Context<'_> = context;
    let this: TokenStream = path(view);
    let full: TokenStream = crate::node::full_path(node_path);
    let names: Vec<&Ident> = fields.iter().map(|field: &Field<'_>| &field.sub.name).collect();
    // The values' view names only the sub-nodes it holds: the `pub` ones (spec §4.3).
    let labels: Vec<String> = fields
        .iter()
        .filter(|field: &&Field<'_>| view != View::Dto || matches!(field.sub.vis, Visibility::Public(_)))
        .map(|field: &Field<'_>| field.sub.name.unraw().to_string())
        .collect();
    let (line, column): (Literal, Literal) =
        (Literal::usize_unsuffixed(site.line), Literal::usize_unsuffixed(site.column));
    let (own, accessor, setter, dto): (TokenStream, TokenStream, TokenStream, TokenStream) =
        (path(View::Own), path(View::Accessor), path(View::Setter), path(View::Dto));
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
    let shared: TokenStream = quote! {
        #cfgs
        impl ::lithia::Generated for #this {
            const NAME: &'static str = #shown;
            const PATH: &'static str = #full;
            const SITE: &'static str = ::core::concat!(::core::file!(), ":", #line, ":", #column);
            const SUBTLES: &'static [&'static str] = &[#(#labels),*];
        }

        #cfgs
        impl ::lithia::Views for #this {
            type Own = #own;
            type Accessor = #accessor;
            type Setter = #setter;
            type Dto = #dto;
        }

        #cfgs
        impl #view_trait for #this {
            #(#members)*
        }
    };
    // The values' view is plain data: its traits and methods beyond these are the user's (spec §4.3).
    let Some(host) = Host::of(&layout.host, view) else { return shared };
    let subtles: TokenStream = subtles_of(fields, &this, cfgs);
    let value: &Type = &layout.host_ty;
    let handle: TokenStream = held(&layout.host, view, &value.to_token_stream());
    let node: TokenStream = match host {
        Host::Derived => quote!(::lithia::DerivedNode),
        _ => quote!(::lithia::SourceNode),
    };
    // A view that reads holds its host-node as `node`, the set-only view in a hidden field (spec §3.3).
    let named_node: bool = view != View::Setter;
    let host_ref: TokenStream =
        if named_node { quote!(::lithia::NodeOf::__lithia_inner(&self.node)) } else { quote!((&self.__lithia_host)) };
    let host_field = |value: TokenStream| -> TokenStream {
        if named_node { quote!(node: ::lithia::NodeOf::__lithia_new(#value)) } else { quote!(__lithia_host: #value) }
    };
    let has_node: TokenStream = if named_node {
        quote! {
            #cfgs
            impl ::lithia::__private::HasNode for #this {
                type Inner = #handle;
            }
        }
    } else {
        TokenStream::new()
    };
    let reads: TokenStream = if host.reads() {
        quote! {
            /// The host-node's current value. Panics if it is a ghost under `disposed: FAIL`.
            #[track_caller]
            pub fn get(&self) -> ::lithia::Ref<#value> {
                ::lithia::Readable::get(#host_ref)
            }

            /// The host-node's current value, or `Err(Ghosted)` where `get` would panic.
            #[must_use = "a read has no effect; use the value or drop the call"]
            pub fn try_get(&self) -> ::core::result::Result<::lithia::Ref<#value>, ::lithia::Ghosted> {
                ::lithia::Readable::try_get(#host_ref)
            }

            /// Stream of the host-node's own values from now on.
            #[must_use = "a stream does nothing unless polled"]
            pub fn changes(&self) -> ::lithia::Changes<#value> {
                ::lithia::Readable::changes(#host_ref)
            }

            /// Clones the sub-graph for a body, recorded as a capture its body only reads.
            #[doc(hidden)]
            pub fn __lithia_capture_ro(&self) -> Self {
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
                ::lithia::__private::field_of(#host_ref);
                #(::lithia::__private::field_of(&self.#names);)*
            }
        }
    } else {
        TokenStream::new()
    };
    let scoped: TokenStream = if host.node() {
        quote! {
            /// Lets the host-node live by its handles alone, its sub-nodes' included.
            #[must_use = "a scoped node lives only while its handles do; bind this one"]
            pub fn scoped(self) -> Self {
                Self { node: ::lithia::NodeOf::__lithia_new(#node::scoped(self.node.__lithia_into())), ..self }
            }
        }
    } else {
        TokenStream::new()
    };
    let sets: TokenStream = if host.writes() {
        quote! {
            /// Replaces the host-node's value; every read sees it immediately. Panics on a ghost.
            #[track_caller]
            pub fn set(&self, value: #value) {
                ::lithia::Writable::set(#host_ref, value);
            }

            /// Like `set`, but hands the value back in `Err(Rejected(value))` instead of panicking.
            #[track_caller]
            pub fn try_set(&self, value: #value) -> ::core::result::Result<(), ::lithia::Rejected<#value>> {
                ::lithia::Writable::try_set(#host_ref, value)
            }
        }
    } else {
        TokenStream::new()
    };
    // A source host-node holds `()`, as only a derived one's type is written (spec §4.3), so `modify` needs no bound.
    let updates: TokenStream = if host == Host::Source {
        quote! {
            /// Replaces the host-node's value with `f` of the current one. Panics on a ghost.
            #[track_caller]
            pub fn update(&self, f: impl ::core::ops::FnOnce(&#value) -> #value) {
                ::lithia::SourceNode::update(#host_ref, f);
            }

            /// Like `update`, but returns `Err(Ghosted)` instead of panicking.
            #[track_caller]
            pub fn try_update(
                &self,
                f: impl ::core::ops::FnOnce(&#value) -> #value,
            ) -> ::core::result::Result<(), ::lithia::Ghosted> {
                ::lithia::SourceNode::try_update(#host_ref, f)
            }

            /// Mutates a copy of the host-node's value in place and publishes it. Panics on a ghost.
            #[track_caller]
            pub fn modify(&self, f: impl ::core::ops::FnOnce(&mut #value)) {
                ::lithia::SourceNode::modify(#host_ref, f);
            }

            /// Like `modify`, but returns `Err(Ghosted)` instead of panicking.
            #[track_caller]
            pub fn try_modify(
                &self,
                f: impl ::core::ops::FnOnce(&mut #value),
            ) -> ::core::result::Result<(), ::lithia::Ghosted> {
                ::lithia::SourceNode::try_modify(#host_ref, f)
            }
        }
    } else {
        TokenStream::new()
    };
    let views: TokenStream = if view == View::Own {
        quote! {
            /// The sub-graph read-only: each source node as its `Accessor`, nested sub-graphs alike.
            #[must_use = "an accessor dropped at once anchors and lets go of its nodes for nothing"]
            pub fn accessor(&self) -> #accessor {
                #accessor {
                    node: ::lithia::NodeOf::__lithia_new(::lithia::__private::View::accessor_view(#host_ref)),
                    #(#names: ::lithia::__private::View::accessor_view(&self.#names),)*
                }
            }

            /// The sub-graph set-only: each source node as its `Setter`, any other an `Unsettable`.
            #[must_use = "a setter dropped at once anchors and lets go of its nodes for nothing"]
            pub fn setter(&self) -> #setter {
                #setter {
                    __lithia_host: ::lithia::__private::View::setter_view(#host_ref),
                    #(#names: ::lithia::__private::View::setter_view(&self.#names),)*
                }
            }
        }
    } else {
        TokenStream::new()
    };
    // A host-node of `()` is never `Display`, and an impl that never applies would still conflict with the user's
    // own (spec §4.3). A bound of a type without parameters holds or fails where it is written, unless it binds a
    // lifetime, which leaves it to each use as a parameter's would be: so the impl is missing where the host-node's
    // value is not `Display`, rather than an error.
    let display: TokenStream = if host.reads() && !matches!(value, Type::Tuple(unit) if unit.elems.is_empty()) {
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
    } else {
        TokenStream::new()
    };
    let readable: TokenStream = if host.reads() {
        quote! {
            #cfgs
            impl ::lithia::Readable for #this {
                type Value = #value;

                #[track_caller]
                fn get(&self) -> ::lithia::Ref<#value> {
                    ::lithia::Readable::get(#host_ref)
                }

                fn try_get(&self) -> ::core::result::Result<::lithia::Ref<#value>, ::lithia::Ghosted> {
                    ::lithia::Readable::try_get(#host_ref)
                }

                fn changes(&self) -> ::lithia::Changes<#value> {
                    ::lithia::Readable::changes(#host_ref)
                }

                fn __lithia_node(&self) -> ::lithia::__private::NodeHandle {
                    ::lithia::Readable::__lithia_node(#host_ref)
                }

                fn __lithia_move_dep(&self, read_only: bool) {
                    ::lithia::Readable::__lithia_move_dep(#host_ref, read_only);
                    #(::lithia::Readable::__lithia_move_dep(&self.#names, read_only);)*
                }
            }
        }
    } else {
        TokenStream::new()
    };
    let writable: TokenStream = if host.writes() {
        quote! {
            #cfgs
            impl ::lithia::Writable for #this {
                type Value = #value;

                #[track_caller]
                fn set(&self, value: #value) {
                    ::lithia::Writable::set(#host_ref, value);
                }

                #[track_caller]
                fn try_set(&self, value: #value) -> ::core::result::Result<(), ::lithia::Rejected<#value>> {
                    ::lithia::Writable::try_set(#host_ref, value)
                }
            }
        }
    } else {
        TokenStream::new()
    };
    let reflow: TokenStream = if host.node() || host == Host::Setter {
        quote! {
            #cfgs
            impl ::lithia::Reflow for #this {
                fn __lithia_reflow_node(&self) -> ::lithia::__private::NodeHandle {
                    ::lithia::Reflow::__lithia_reflow_node(#host_ref)
                }
            }
        }
    } else {
        TokenStream::new()
    };
    let dispose: TokenStream = if host.node() {
        quote! {
            #cfgs
            impl ::lithia::Dispose for #this {
                fn __lithia_dispose_node(&self) -> ::lithia::__private::NodeHandle {
                    ::lithia::Dispose::__lithia_dispose_node(#host_ref)
                }
            }
        }
    } else {
        TokenStream::new()
    };
    // Every view names its host-node, an `Unsettable` too, though it holds no handle of it (spec §5.1).
    let id: TokenStream = quote! {
        #cfgs
        impl ::lithia::__private::HandleId for #this {
            fn __lithia_node_id(&self) -> ::lithia::__private::NodeId {
                ::lithia::__private::HandleId::__lithia_node_id(#host_ref)
            }
        }

        #cfgs
        #[allow(dead_code)]
        impl #this {
            /// The host-node's identity, as its handle's `id()` gives it.
            pub fn id(&self) -> ::lithia::NodeId {
                ::lithia::__private::HandleId::__lithia_node_id(#host_ref)
            }
        }
    };
    let view_impl: TokenStream = if view == View::Own {
        quote! {
            #cfgs
            impl ::lithia::__private::View for #this {
                type Accessor = #accessor;
                type Setter = #setter;

                fn accessor_view(&self) -> Self::Accessor {
                    self.accessor()
                }

                fn setter_view(&self) -> Self::Setter {
                    self.setter()
                }
            }
        }
    } else {
        TokenStream::new()
    };
    let cloned_host: TokenStream = host_field(quote!(::core::clone::Clone::clone(#host_ref)));
    let shown_host: &str = if named_node { "node" } else { "host" };
    // A view of handles is `Clone` and `Debug` as every handle is (spec §4.3).
    quote! {
        #shared

        #cfgs
        impl ::core::clone::Clone for #this {
            fn clone(&self) -> Self {
                Self {
                    #cloned_host,
                    #(#names: ::core::clone::Clone::clone(&self.#names),)*
                }
            }
        }

        #cfgs
        impl ::core::fmt::Debug for #this {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.debug_struct(#shown).field(#shown_host, #host_ref).finish_non_exhaustive()
            }
        }

        #display

        #cfgs
        #[allow(dead_code)]
        impl #this {
            /// The host-node's handle.
            pub fn host(&self) -> &#handle {
                #host_ref
            }

            /// The stable name of this type, `Generated::NAME`.
            pub fn name(&self) -> &'static str {
                <Self as ::lithia::Generated>::NAME
            }

            /// The node path: lithia's variant of a URL for nodes, `Generated::PATH`, as `app::shop::make@pos`.
            pub fn path(&self) -> &'static str {
                <Self as ::lithia::Generated>::PATH
            }

            /// Where its `node!` call is written, `Generated::SITE`, as `file:line:column`.
            pub fn site(&self) -> &'static str {
                <Self as ::lithia::Generated>::SITE
            }

            /// The names of its subtles, its sub-nodes, in the order they are declared: `Generated::SUBTLES`.
            pub fn subtles(&self) -> &'static [&'static str] {
                <Self as ::lithia::Generated>::SUBTLES
            }

            #reads
            #scoped
            #sets
            #updates
            #views
        }

        #cfgs
        impl ::lithia::__private::Sealed for #this {}

        #cfgs
        #[diagnostic::do_not_recommend]
        impl ::lithia::__private::OwnedHandle for #this {
            type Handle = Self;

            fn __lithia_owned(self) -> Self {
                self
            }
        }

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

#[cfg(test)]
mod tests {
    use proc_macro2::TokenTree;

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
        of_sites(&sites, &[], "src/a.rs", line, column, &Carried::default())
    }

    #[test]
    fn without_a_file_types_defines_nothing_and_says_how_rust_analyzer_gives_one() {
        let expanded: TokenStream = expand(TokenStream::new(), None, "src/lib.rs", 1, 1, &Carried::default());
        assert_eq!(errors(expanded.clone()), [NO_FILE]);
        assert!(!expanded.to_string().contains("struct"));
        assert!(NO_FILE.contains("RUST_ANALYZER_USE_POSTCARD=1") && !NO_FILE.contains("toolchain"));
    }

    #[test]
    fn a_file_not_read_or_a_call_not_found_is_an_error_and_input_is_refused() {
        let absent: std::path::PathBuf =
            std::env::temp_dir().join(format!("lithia-types-absent-{}.rs", std::process::id()));
        assert_eq!(
            errors(expand(TokenStream::new(), Some(&absent), "src/x.rs", 1, 1, &Carried::default())),
            ["lithia::types!() could not read its file, src/x.rs"]
        );
        let sites: FileSites = FileSites::parse("fn main() {}\n").expect("the file parses");
        let none: Carried = Carried::default();
        assert!(errors(of_sites(&sites, &[], "src/x.rs", 1, 1, &none))[0].contains("is not where its file has it"));
        // Input that is no attributes is refused, and the file is still read.
        let input: TokenStream = quote!(Pos);
        assert_eq!(
            errors(expand(input, Some(&absent), "src/x.rs", 1, 1, &none)),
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
        let imported = |name: &str, path: &str, item: &str, site: &str, fix: &str| -> String {
            format!(
                "`{name}` is a name this module imports, `{path}`, at src/a.rs:{item}, and the `let` of the `node!` at \
                 src/a.rs:{site} names it: {fix}, or give the `node!` a name of its own, and `lithia::types!()` \
                 defines its type"
            )
        };
        assert_eq!(
            errors_of(source),
            [
                "`Pos` names two `node!`s of this module, at src/a.rs:8:18 and at src/a.rs:9:18".to_owned(),
                clash("Taken", "10:20", "declares the struct", "3:8"),
                // A leaf its `let` names takes the name as a sub-graph does.
                "`Pos` names two `node!`s of this module, at src/a.rs:8:18 and at src/a.rs:11:18".to_owned(),
                // An import of the site's own name says which, and how to mend it, a leaf by its handle.
                imported(
                    "Used",
                    "other::Used",
                    "5:13",
                    "13:19",
                    "lithia defines the types of nodes itself, so write the handle in place of `Used`, as \
                     `let u: SourceNode<u8> = …`",
                ),
                imported(
                    "Renamed",
                    "other::Point as Renamed",
                    "5:28",
                    "14:22",
                    "lithia defines a sub-graph's type only where its `node!` names it, so make `Renamed` by the \
                     `node!` that names it and call that",
                ),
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
    fn a_functions_value_named_by_its_return_type_collides_as_a_lets_does() {
        let source: &str = "lithia::types!();\n\nstruct Taken;\n\nfn a() -> Taken { node!(1u8) }\n\nfn b() -> Pos { \
                            node!(x: u32 = 1) }\n\nfn c() -> PosDto { node!(y: u32 = 2) }\n";
        assert_eq!(
            errors_of(source),
            [
                "lithia::types!() generates the type `Taken` for the `node!` at src/a.rs:5:19, whose function's \
                 return type names it, and this module declares the struct `Taken` at src/a.rs:3:8; rename one of \
                 the two",
                "lithia::types!() generates the type `PosDto` for two `node!`s of this module: at src/a.rs:7:17, whose \
                 function's return type names `Pos`, and at src/a.rs:9:20, whose function's return type names it; \
                 name one of the two apart",
            ]
        );
    }

    #[test]
    fn a_node_path_two_sub_graphs_take_is_reported_at_both() {
        let source: &str = "lithia::types!();\n\nimpl From<u32> for Shop {\n    fn from(n: u32) -> Shop { let stock = node!(a: n); \
                            todo!() }\n}\n\nimpl From<u32> for Shop {\n    fn from(n: u32) -> Shop { let stock = node!(a: n); \
                            todo!() }\n}\n";
        assert_eq!(
            errors_of(source),
            ["two sub-graphs of this module take the node path `<Shop as From<u32>>::from@stock`, at src/a.rs:4:43 \
              and at src/a.rs:8:43; bind one by another name"]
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
    fn a_named_leaf_is_an_alias_of_its_handle_and_of_each_views() {
        let source: &str = "lithia::types!();\n\nfn a(n: SourceNode<u32>, p: Pos) {\n    \
                            let b: Bar = node!(5u32);\n    let d: Doubled = node!(|n|: Vec<K> { Vec::new() });\n    \
                            let s: Seen = node!(n.accessor());\n    let u: Unknown = node!(5);\n    \
                            let l: Leafy = node!(p);\n}\n\nfn b() {\n    let p: Pos = node!(x: u8 = 1);\n}\n";
        let defined: String = expanded_at(source, 0).to_string().replace(' ', "");
        let aliases = |name: &str, views: [&str; 4]| -> bool {
            ["", "Accessor", "Setter", "Dto"]
                .iter()
                .zip(views)
                .all(|(suffix, ty): (&&str, &str)| defined.contains(&format!("pubtype{name}{suffix}={ty};")))
        };
        let source_views: [&str; 4] =
            ["::lithia::SourceNode<u32>", "::lithia::Accessor<u32>", "::lithia::Setter<u32>", "u32"];
        assert!(aliases("Bar", source_views), "{defined}");
        let derived: [&str; 4] = [
            "::lithia::DerivedNode<Vec<K>>",
            "::lithia::DerivedNode<Vec<K>>",
            "::lithia::Unsettable<Vec<K>>",
            "Vec<K>",
        ];
        assert!(aliases("Doubled", derived), "{defined}");
        let seen: [&str; 4] =
            ["::lithia::Accessor<u32>", "::lithia::Accessor<u32>", "::lithia::Unsettable<u32>", "u32"];
        assert!(aliases("Seen", seen), "{defined}");
        // A leaf of a named sub-graph given by name is that type's views.
        assert!(aliases("Leafy", ["Pos", "PosAccessor", "PosSetter", "PosDto"]), "{defined}");
        // A leaf whose value says no type is defined with the stand-in, which its `node!` reports.
        assert!(defined.contains("pubtypeUnknown=::lithia::SourceNode<::lithia::__private::Untyped>;"), "{defined}");
        assert!(defined.contains("modlithia_types{#[allow(unused_imports)]usesuper::*;"), "{defined}");
        assert!(defined.contains("pubuseself::lithia_types::*;"), "{defined}");
    }

    #[test]
    fn only_a_view_whose_host_node_reads_a_value_of_another_type_than_unit_is_display() {
        let source: &str = "lithia::types!();\n\nfn a(n: SourceNode<u32>) {\n    let r: Rect = node!(w: u32 = 1);\n    \
                            let t: Till = node!(|n|: u32 (c: u32) { emit { c: 1 }; 1 });\n    \
                            let u: Unit = node!(|n|: () (c: u32) { emit { c: 1 }; });\n}\n";
        let defined: String = expanded_at(source, 0).to_string().replace(' ', "");
        // A `Display` that never applies would still conflict with a user's own (spec §4.3).
        let display = |name: &str| -> bool {
            defined.contains(&format!("::core::fmt::Displayforself::lithia_types::{name}where"))
        };
        assert_eq!((display("Rect"), display("Till"), display("Unit")), (false, true, false), "{defined}");
        // It holds where the host-node's handle is `Display`, which a set-only view's never is, nor the values'.
        let views: [bool; 3] = [display("TillAccessor"), display("TillSetter"), display("TillDto")];
        assert_eq!(views, [true, false, false], "{defined}");
        assert!(defined.contains("for<'__lithia>::lithia::DerivedNode<u32>:::core::fmt::Display"), "{defined}");
    }

    #[test]
    fn a_field_of_another_modules_named_type_is_held_by_its_path_in_each_view() {
        let source: &str = "lithia::types!();\n\nmod other {\n    lithia::types!();\n    fn e() {\n        \
                            let e: Elsewhere = node!(a: u8 = 1);\n        let l: Level = node!(2u16);\n    }\n}\n\n\
                            fn h(m: other::Elsewhere) {\n    \
                            let h: Holds = node!(pub m: m, s: super::x::Y = y(), l: other::Level = l());\n}\n";
        let defined: String = expanded_at(source, 0).to_string().replace(' ', "");
        // In the types' module a path is written one module up; `other` reaches it through the module's glob.
        for view in ["", "Accessor", "Setter", "Dto"] {
            assert!(defined.contains(&format!("pubm:other::Elsewhere{view},")), "{view} in {defined}");
        }
        assert!(defined.contains("pub(super)l:::lithia::SourceNode<u16>,"), "{defined}");
        assert!(defined.contains("pub(super)s:::lithia::Accessor<super::super::x::Y>,"), "{defined}");
        // The trait's associated type is bound by the other type's trait.
        assert!(defined.contains("typeM:other::ElsewhereView;"), "{defined}");
        assert!(defined.contains("typeM=other::ElsewhereSetter;"), "{defined}");
    }

    /// Each field of the struct `name` among the items of `tokens`, its modules' included, as `vis name: type`.
    fn fields_of(tokens: &TokenStream, name: &str) -> Vec<String> {
        /// The fields of the struct of its name, as they are found.
        struct Fields<'a>(&'a str, Vec<String>);

        impl<'ast> Visit<'ast> for Fields<'_> {
            fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
                if item.ident == self.0 {
                    for field in &item.fields {
                        let (vis, ident, ty): (&Visibility, &Option<Ident>, &Type) =
                            (&field.vis, &field.ident, &field.ty);
                        self.1.push(quote!(#vis #ident: #ty).to_string().replace(' ', ""));
                    }
                }
            }
        }

        let file: syn::File = syn::parse2(tokens.clone()).expect("the types parse");
        let mut fields: Fields<'_> = Fields(name, Vec::new());
        fields.visit_file(&file);
        fields.1
    }

    #[test]
    fn every_view_holds_each_sub_node_as_its_role_takes_it_there() {
        let source: &str = "lithia::types!();\n\nfn a(c: SourceNode<u8>) {\n    let size: Size = node!(w: 1u8);\n    \
                            let p: Pos = node!(pub x: u32 = 1, pub d: u8 = |x| 2, pub a: c.accessor(), \
                            pub n: node!(w: u16 = 3), pub s: size);\n}\n";
        let expanded: TokenStream = expanded_at(source, 0);
        let table: [(&str, [&str; 4]); 7] = [
            ("pubnode", ["::lithia::NodeOf<Pos>", "::lithia::NodeOf<PosAccessor>", "", ""]),
            ("pub(super)__lithia_host", ["", "", "::lithia::Setter<()>", ""]),
            ("pubx", ["::lithia::SourceNode<u32>", "::lithia::Accessor<u32>", "::lithia::Setter<u32>", "u32"]),
            ("pubd", ["::lithia::DerivedNode<u8>", "::lithia::DerivedNode<u8>", "::lithia::Unsettable<u8>", "u8"]),
            ("puba", ["::lithia::Accessor<u8>", "::lithia::Accessor<u8>", "::lithia::Unsettable<u8>", "u8"]),
            ("pubn", ["__lithia_Pos__N", "__lithia_Pos__NAccessor", "__lithia_Pos__NSetter", "__lithia_Pos__NDto"]),
            ("pubs", ["Size", "SizeAccessor", "SizeSetter", "SizeDto"]),
        ];
        for (at, view) in ["", "Accessor", "Setter", "Dto"].into_iter().enumerate() {
            let held: Vec<String> = table
                .iter()
                .filter(|(_, types): &&(&str, [&str; 4])| !types[at].is_empty())
                .map(|(field, types): &(&str, [&str; 4])| format!("{field}:{}", types[at]))
                .collect();
            assert_eq!(fields_of(&expanded, &format!("Pos{view}")), held, "Pos{view} in {expanded}");
        }
        // A nested type, its views and trait are re-exported.
        let defined: String = expanded.to_string().replace(' ', "");
        for name in ["N", "NAccessor", "NSetter", "NDto", "NView"] {
            assert!(defined.contains(&format!("pubusesuper::__lithia_Pos__{name}as{name};")), "{name} in {defined}");
        }
    }

    #[test]
    fn the_values_view_holds_only_pub_sub_nodes_and_no_host_nodes_value() {
        let source: &str = "lithia::types!();\n\nfn a(n: SourceNode<u32>) {\n    \
                            let t: Till = node!(|n|: u64 (pub c: u32, d: u32) { emit { c: 1, d: 2 }; 1 });\n    \
                            let p: Pos = node!(pub x: u8 = 1, y: u8 = 2, pub(crate) z: u8 = 3, pub(super) v: u8 = 4, \
                            pub(in crate::a) w: u8 = 5, pub(self) u: u8 = 6, pub s: node!(pub h: u8 = 7, i: u8 = 8), \
                            m: node!(pub k: u8 = 9));\n}\n";
        let expanded: TokenStream = expanded_at(source, 0);
        // A host-node's value has no visibility of its own, so only its views of handles hold it, by its handle.
        let till: [&str; 3] = [
            "pubnode:::lithia::NodeOf<Till>",
            "pubc:::lithia::DerivedNode<u32>",
            "pub(super)d:::lithia::DerivedNode<u32>",
        ];
        assert_eq!(
            (fields_of(&expanded, "Till"), fields_of(&expanded, "TillDto")),
            (till.map(String::from).to_vec(), vec!["pubc:u32".to_owned()])
        );
        // Whatever is not `pub` is left out, a nested sub-graph with all it holds, whose own values hold its `pub` ones.
        let values: [(&str, Vec<&str>); 3] = [
            ("PosDto", vec!["pubx:u8", "pubs:__lithia_Pos__SDto"]),
            ("__lithia_Pos__SDto", vec!["pubh:u8"]),
            ("__lithia_Pos__MDto", vec!["pubk:u8"]),
        ];
        for (name, held) in values {
            assert_eq!(fields_of(&expanded, name), held, "{name} in {expanded}");
        }
        assert_eq!(fields_of(&expanded, "Pos").len(), 9, "{expanded}");
    }

    #[test]
    fn each_view_links_to_the_others_and_has_the_types_trait_of_its_pub_sub_nodes() {
        let source: &str = "lithia::types!();\n\nfn a() {\n    \
                            let p: Pos = node!(pub x: u32 = 1, y: u8 = 2, pub(crate) z: u8 = 3, \
                            pub n: node!(pub w: u16 = 3));\n}\n";
        let defined: String = expanded_at(source, 0).to_string().replace(' ', "");
        let types: &str = "self::lithia_types::";
        for view in ["Pos", "PosAccessor", "PosSetter", "PosDto"] {
            let links: String = format!(
                "impl::lithia::Viewsfor{types}{view}{{typeOwn={types}Pos;typeAccessor={types}PosAccessor;\
                 typeSetter={types}PosSetter;typeDto={types}PosDto;}}"
            );
            assert!(defined.contains(&links), "{view} in {defined}");
            assert!(defined.contains(&format!("impl{types}PosViewfor{types}{view}{{")), "{view} in {defined}");
        }
        assert!(defined.contains("pubtraitPosView:::lithia::Views+::lithia::Generated{"), "{defined}");
        // A getter for each `pub` sub-node only, a nested one's type bound by its own trait.
        assert!(defined.contains("typeX;") && defined.contains("typeN:__lithia_Pos__NView;"), "{defined}");
        assert!(defined.contains("fnx(&self)->&<SelfasPosView>::X;"), "{defined}");
        assert!(!defined.contains("typeY") && !defined.contains("typeZ"), "{defined}");
        assert!(
            defined.contains("typeX=::lithia::Setter<u32>;fnx(&self)->&::lithia::Setter<u32>{&self.x}"),
            "{defined}"
        );
        assert!(defined.contains("typeN=self::lithia_types::__lithia_Pos__NDto;"), "{defined}");
        assert!(defined.contains("pubtrait__lithia_Pos__NView:::lithia::Views+::lithia::Generated{"), "{defined}");
    }

    #[test]
    fn pub_sub_nodes_whose_names_make_no_associated_type_or_one_alike_are_refused() {
        let source: &str = "lithia::types!();\n\nfn a() {\n    let p: Pos = node!(pub a_b: u8 = 1, pub a__b: u8 = 2, \
                            pub self_: u8 = 3, _x: u8 = 4, pub x: u8 = 5, \
                            pub n: node!(pub c_d: u8 = 1, pub c__d: u8 = 2));\n}\n";
        assert_eq!(
            errors_of(source),
            [
                "the `pub` sub-node `self_` of `Pos` at src/a.rs:4:18 has no associated type in `PosView`: `self_` is \
                 `Self` in PascalCase, which Rust reserves; name the field apart",
                "`PosView` takes the associated type `AB` twice in `Pos` at src/a.rs:4:18: for the `pub` sub-nodes \
                 `a_b` and `a__b`; name one of the fields apart",
                "`pos::NView` takes the associated type `CD` twice in `Pos` at src/a.rs:4:18: for the `pub` sub-nodes \
                 `c_d` and `c__d`; name one of the fields apart",
            ]
        );
        assert!(!expanded_at(source, 0).to_string().contains("struct"));
    }

    #[test]
    fn a_nested_types_views_and_trait_take_their_names_in_its_module() {
        let source: &str = "lithia::types!();\n\nfn a() {\n    let p: Pos = node!(size: node!(x: u8 = 1), \
                            size_dto: node!(y: u8 = 1), size_view: node!(z: u8 = 1));\n}\n";
        assert_eq!(
            errors_of(source),
            [
                "`pos::SizeDto` is defined twice in `Pos` at src/a.rs:4:18: as the values of the sub-graph `size` and \
                 as the type of the sub-graph `size_dto`; name one of the fields apart",
                "`pos::SizeView` is defined twice in `Pos` at src/a.rs:4:18: as the trait of the sub-graph `size` and \
                 as the type of the sub-graph `size_view`; name one of the fields apart",
            ]
        );
    }

    #[test]
    fn attributes_go_on_the_views_they_name_and_the_ecosystems_on_its_view_and_no_alias() {
        let source: &str = "lithia::types!(#[derive(Debug)] #[non_exhaustive], Dto: #[derive(PartialEq, Default)], \
                            Setter: #[doc(hidden)]);\n\nfn a() {\n    \
                            let p: Pos = node!(x: u32 = 1, n: node!(w: u16 = 3, i: node!(v: u8 = 4)));\n    \
                            let b: Bar = node!(5u32);\n}\n";
        let file: std::path::PathBuf =
            std::env::temp_dir().join(format!("lithia-types-attributes-{}.rs", std::process::id()));
        std::fs::write(&file, source).expect("written");
        let found: Vec<lithia_ecosystem::Attribute> = crate::node::schema_attributes();
        let given: TokenStream = quote! {
            #[derive(Debug)] #[non_exhaustive], Dto: #[derive(PartialEq, Default)], Setter: #[doc(hidden)]
        };
        let expanded: TokenStream = expand(given, Some(&file), "src/a.rs", 1, 1, &carried::ecosystem(&found));
        let _ = std::fs::remove_file(&file);
        let defined: String = expanded.to_string().replace(' ', "");
        // Each view's structs, nested ones too, carry its attributes after their own, in the order given.
        let (handles, setter, dto): (&str, &str, &str) = (
            "#[allow(dead_code)]#[non_exhaustive]pubstruct",
            "#[allow(dead_code)]#[non_exhaustive]#[doc(hidden)]pubstruct",
            "#[allow(dead_code)]#[derive(Debug)]#[non_exhaustive]#[derive(PartialEq,Default)]\
             #[cfg_attr(feature=\"schema\",derive(::schema::Schema))]pubstruct",
        );
        for name in ["Pos", "__lithia_Pos__N", "__lithia_Pos__N_I"] {
            for (carried, view) in [(handles, ""), (handles, "Accessor"), (setter, "Setter"), (dto, "Dto")] {
                assert!(defined.contains(&format!("{carried}{name}{view}{{")), "{name}{view} in {defined}");
            }
        }
        assert_eq!(defined.matches("derive(PartialEq,Default)").count(), 3, "{defined}");
        assert_eq!(defined.matches("::schema::Schema").count(), 3, "{defined}");
        assert!(defined.contains("pubtypeBar=::lithia::SourceNode<u32>;"), "{defined}");
        // An alias carries its doc and no attribute given or the ecosystem's.
        assert!(defined.contains("\"]#[allow(dead_code)]pubtypeBarDto=u32;"), "{defined}");
    }
}
