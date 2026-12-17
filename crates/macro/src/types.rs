// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `lithia::types!()`: the named sub-graph types of a module, read from its file (spec §3.7, §4.3).

use std::path::Path;

use proc_macro2::{Literal, Span, TokenStream, TokenTree};
use quote::{ToTokens, format_ident, quote};
use syn::ext::IdentExt;
use syn::visit::{self, Visit};
use syn::{Ident, Type};

use lithia_parsing::{
    Collision, FileSites, Layout, Local, LocalKind, NodeInput, NotFound, Placement, Position, Rival, Role, Site, Sub,
    built_together, file_sites, module_name, nested_name,
};

/// Why `types!()` defines nothing where it is given no file, and how rust-analyzer gives it one.
pub(crate) const NO_FILE: &str = "lithia::types!() reads its module's file for the sub-graphs it names, and was \
     given no file: rust-analyzer gives a macro its file only under its postcard protocol, with \
     `RUST_ANALYZER_USE_POSTCARD=1` in its environment (in VS Code, `\"rust-analyzer.server.extraEnv\": \
     { \"RUST_ANALYZER_USE_POSTCARD\": \"1\" }`); rustc always gives it, so builds are unaffected";

/// Why a `types!()` inside an item defines nothing.
const IN_ITEM: &str = "lithia::types!() stands among its module's items, not inside a function, impl, trait or \
                       `const`: the types it defines are its module's";

/// Expands `types!()` at `line` and `column` of `file`, which messages call `shown`.
pub(crate) fn expand(input: TokenStream, file: Option<&Path>, shown: &str, line: usize, column: usize) -> TokenStream {
    if let Some(tree) = input.into_iter().next() {
        return error(tree.span(), "lithia::types!() takes no input; it reads the module it stands in");
    }
    let Some(file): Option<&Path> = file else { return error(Span::call_site(), NO_FILE) };
    match file_sites(file) {
        Ok(sites) => of_sites(&sites, shown, line, column),
        Err(why) => not_found(why, shown),
    }
}

/// A name `types!()` defines among its module's items, for a site built under `cfgs`.
struct Defined {
    name: String,
    cfgs: Vec<String>,
    /// What it is, for a message: "the type of the sub-graph at …".
    what: String,
}

/// The types of the module of the `types!()` call at `line` and `column` among `sites`, its file's,
/// and an error for each name the module takes twice and each type it cannot define.
pub(crate) fn of_sites(sites: &FileSites, shown: &str, line: usize, column: usize) -> TokenStream {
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
    for Collision { name, site, rival } in &collisions {
        let message: String = match rival {
            Rival::Site(earlier) => {
                format!("`{name}` names two sub-graphs of this module, at {} and at {}", at(*earlier), at(*site))
            }
            Rival::Item(item) => format!(
                "`{name}` names the sub-graph at {}, and this module declares `{name}` at {}",
                at(*site),
                at(*item)
            ),
            Rival::Route(earlier) => format!(
                "two sub-graphs of this module take the route `{name}`, at {} and at {}; bind one by another name",
                at(*earlier),
                at(*site)
            ),
        };
        out.extend(error(Span::call_site(), &message));
    }
    let mut defined: Vec<Defined> = Vec::new();
    for site in &named {
        let Some(layout): Option<Layout> = site.input().as_ref().and_then(NodeInput::layout) else { continue };
        let name: String = site.name();
        let place: String = at(site.position);
        let mut refusals: Vec<String> = unnameable(site, &layout, &name, &place);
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
                     declares `{module}` at {}",
                    at(item)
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
        let cfgs: TokenStream = site.cfgs.iter().filter_map(|cfg: &String| cfg.parse::<TokenStream>().ok()).collect();
        let kind: Ident = kind_param(&layout);
        let context: Context<'_> = Context { cfgs: &cfgs, kind: &kind, site: site.position };
        let ident: Ident = Ident::new(&name, Span::call_site());
        let mut items: TokenStream = TokenStream::new();
        let mut impls: TokenStream = TokenStream::new();
        let tree: Tree<'_> = Tree { ident: &ident, chain: vec![name.clone()], shown: name.clone(), depth: 0 };
        let module: TokenStream = define(&layout, &tree, &site.url(), &context, &mut items, &mut impls);
        out.extend(items);
        out.extend(module);
        out.extend(impls);
    }
    out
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

/// The names in the types a site spells, in its sub-nodes and own type and its nested sub-graphs', that
/// its enclosing items bring into scope, which its type, defined among the module's items, cannot name.
fn unnameable(site: &Site, layout: &Layout, name: &str, place: &str) -> Vec<String> {
    let mut mentions: Mentions = Mentions(Vec::new());
    mentions.layout(layout);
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
            if let Role::Graph(tokens) = &sub.role
                && let Some(inner) = nested(tokens)
            {
                self.layout(&inner);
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
        let Role::Graph(tokens) = &sub.role else { continue };
        let Some(inner) = nested(tokens) else { continue };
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
        if has_graphs(&inner) {
            let nested_module: String = module_name(&nested.to_string()).unraw().to_string();
            names.push((nested_module, format!("the module of the types nested in the sub-graph `{field}`")));
        }
        refusals.extend(nested_refusals(&inner, &format!("{prefix}::{nested}"), name, place));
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

/// What every item of one named site's types carries: its `cfg`s, the kind parameter's name, its call.
struct Context<'a> {
    cfgs: &'a TokenStream,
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
    layout.subs.iter().any(|sub: &Sub| matches!(sub.role, Role::Graph(_)) && nested_layout(sub).is_some())
}

/// The layout of a sub-node that is a nested sub-graph whose input parses.
fn nested_layout(sub: &Sub) -> Option<Layout> {
    match &sub.role {
        Role::Graph(tokens) => nested(tokens),
        _ => None,
    }
}

/// The layout of a nested sub-graph's input; its role says it makes one.
fn nested(tokens: &TokenStream) -> Option<Layout> {
    syn::parse2::<NodeInput>(tokens.clone()).ok().as_ref().and_then(NodeInput::layout)
}

/// The kind parameter's name: `K`, unless a type the layout spells names a `K` of its own.
fn kind_param(layout: &Layout) -> Ident {
    fn mentions(tokens: TokenStream, name: &str) -> bool {
        tokens.into_iter().any(|tree: TokenTree| match tree {
            TokenTree::Ident(ident) => ident == name,
            TokenTree::Group(group) => mentions(group.stream(), name),
            _ => false,
        })
    }
    fn spelled(layout: &Layout, out: &mut TokenStream) {
        layout.host_ty.to_tokens(out);
        for sub in &layout.subs {
            sub.ty.to_tokens(out);
            if let Role::Graph(tokens) = &sub.role
                && let Some(inner) = nested(tokens)
            {
                spelled(&inner, out);
            }
        }
    }
    let mut types: TokenStream = TokenStream::new();
    spelled(layout, &mut types);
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

/// The handle type of `role` in the kind `kind`, for a node of `ty`.
fn role_type(role: &Role, kind: &Ident, ty: &TokenStream) -> TokenStream {
    let member: Ident = match role {
        Role::Derived => format_ident!("Derived"),
        Role::Accessor => format_ident!("Accessor"),
        Role::Source | Role::Graph(_) => format_ident!("Source"),
    };
    quote!(<#kind as ::lithia::Kind>::#member<#ty>)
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

/// Defines `tree`'s type and those nested in it, under hidden names, in `items`, their impls in `impls`;
/// returns the module naming the nested ones, `pub mod pos { pub use super::__lithia_Pos__Size as Size; }`.
fn define(
    layout: &Layout,
    tree: &Tree<'_>,
    route: &str,
    context: &Context<'_>,
    items: &mut TokenStream,
    impls: &mut TokenStream,
) -> TokenStream {
    let Context { cfgs, kind, .. }: &Context<'_> = context;
    let Tree { ident, chain, shown, depth }: &Tree<'_> = tree;
    let last: &String = chain.last().unwrap_or(&chain[0]);
    let module: Ident = module_name(last);
    let up: TokenStream = supers(depth + 1);
    let mut reexports: Vec<TokenStream> = Vec::new();
    let mut fields: Vec<TokenStream> = Vec::new();
    let mut field_types: Vec<TokenStream> = Vec::new();
    for sub in &layout.subs {
        let Sub { vis, name: sub_name, ty, role }: &Sub = sub;
        let inner: Option<(Layout, Ident)> = nested_layout(sub).zip(nested_name(sub_name).ok());
        let (field_type, doc): (TokenStream, String) = match inner {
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
                let inner_module: TokenStream = define(&inner, &inner_tree, &inner_route, context, items, impls);
                reexports.push(quote! {
                    #[doc(inline)]
                    pub use #up::#inner_ident as #nested;
                    #inner_module
                });
                (quote!(#inner_ident<#kind>), format!("The sub-graph `{}`.", sub_name.unraw()))
            }
            None => {
                let handle: TokenStream = role_type(role, kind, &untyped(ty.as_ref()));
                (handle, format!("The sub-node `{}`.", sub_name.unraw()))
            }
        };
        fields.push(quote!(#[doc = #doc] #vis #sub_name: #field_type,));
        field_types.push(field_type);
    }
    let host: TokenStream = role_type(&layout.host, kind, &layout.host_ty.to_token_stream());
    let name: &str = shown.rsplit("::").next().unwrap_or(shown);
    let doc: String = format!(
        "A named sub-graph: its host-node and sub-nodes, as the `node!` that names it makes them. \
         `{name}<Accessor>` and `{name}<Setter>` are its views."
    );
    // A nested type is defined among the site module's items, so the types it spells resolve as the
    // site's do, and is named in its module by a re-export (spec §4.3).
    let hidden_attrs: TokenStream =
        if *depth == 0 { TokenStream::new() } else { quote!(#[doc(hidden)] #[allow(non_camel_case_types)]) };
    items.extend(quote! {
        #[doc = #doc]
        #cfgs
        #hidden_attrs
        #[allow(dead_code)]
        pub struct #ident<#kind: ::lithia::Kind = ::lithia::Own> {
            __lithia_host: #host,
            #(#fields)*
        }
    });
    impls.extend(impls_of(layout, ident, shown, route, &host, &field_types, context));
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
    path: &Ident,
    shown: &str,
    route: &str,
    host: &TokenStream,
    field_types: &[TokenStream],
    context: &Context<'_>,
) -> TokenStream {
    let Context { cfgs, kind: k, site }: &Context<'_> = context;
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
    let own: TokenStream = quote!(#path<::lithia::Own>);
    quote! {
        #cfgs
        #generic ::core::clone::Clone for #path<#k> {
            fn clone(&self) -> Self {
                Self {
                    __lithia_host: ::core::clone::Clone::clone(&self.__lithia_host),
                    #(#names: ::core::clone::Clone::clone(&self.#names),)*
                }
            }
        }

        #cfgs
        #generic ::core::fmt::Debug for #path<#k> {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                f.debug_struct(#shown).field("host", &self.__lithia_host).finish_non_exhaustive()
            }
        }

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

        #cfgs
        #generic ::lithia::Generated for #path<#k> {
            const NAME: &'static str = #shown;
            const URL: &'static str = ::core::concat!(::core::module_path!(), "/", #route);
            const SITE: &'static str = ::core::concat!(::core::file!(), ":", #line, ":", #column);
            const NAMES: &'static [&'static str] = &[#(#labels),*];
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

            /// The sub-nodes' names in the order they are declared, `Generated::NAMES`.
            pub fn names(&self) -> &'static [&'static str] {
                <Self as ::lithia::Generated>::NAMES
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
                ::lithia::__private::field_of(&self.__lithia_host);
                #(::lithia::__private::field_of(&self.#names);)*
            }
        }

        #cfgs
        #generic ::lithia::__private::Sealed for #path<#k> {}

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
        of_sites(&sites, "src/a.rs", line, column)
    }

    #[test]
    fn without_a_file_types_defines_nothing_and_says_how_rust_analyzer_gives_one() {
        let expanded: TokenStream = expand(TokenStream::new(), None, "src/lib.rs", 1, 1);
        assert_eq!(errors(expanded.clone()), [NO_FILE]);
        assert!(!expanded.to_string().contains("struct"));
        assert!(NO_FILE.contains("RUST_ANALYZER_USE_POSTCARD=1") && !NO_FILE.contains("toolchain"));
    }

    #[test]
    fn a_file_not_read_or_a_call_not_found_is_an_error_and_input_is_refused() {
        let absent: std::path::PathBuf =
            std::env::temp_dir().join(format!("lithia-types-absent-{}.rs", std::process::id()));
        assert_eq!(
            errors(expand(TokenStream::new(), Some(&absent), "src/x.rs", 1, 1)),
            ["lithia::types!() could not read its file, src/x.rs"]
        );
        let sites: FileSites = FileSites::parse("fn main() {}\n").expect("the file parses");
        assert!(errors(of_sites(&sites, "src/x.rs", 1, 1))[0].contains("is not where its file has it"));
        let input: TokenStream = quote!(Pos);
        assert!(errors(expand(input, Some(&absent), "src/x.rs", 1, 1))[0].contains("takes no input"));
    }

    #[test]
    fn collisions_name_both_places() {
        let source: &str = "lithia::types!();\n\nstruct Taken;\nmod pos {}\n\nfn a() {\n    let p: Pos = node!(x: u32 = 1);\n    \
                            let q: Pos = node!(y: u32 = 2);\n    let t: Taken = node!(z: u32 = 3);\n    \
                            let n: Pos = node!(1);\n    let r: Rect = node!(inner: node!(w: u32 = 1));\n}\n\nfn b() {\n    \
                            let s: Spot = node!(size: node!(h: u8 = 2));\n}\n\nmod rect {}\n";
        assert_eq!(
            errors_of(source),
            [
                "`Pos` names two sub-graphs of this module, at src/a.rs:7:18 and at src/a.rs:8:18",
                "`Taken` names the sub-graph at src/a.rs:9:20, and this module declares `Taken` at src/a.rs:3:8",
                "`Rect` at src/a.rs:11:19 holds sub-graphs, whose types go in the module `rect`, and this module \
                 declares `rect` at src/a.rs:18:5",
            ]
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
    fn the_kind_parameter_is_named_apart_from_the_types_spelled() {
        let layout =
            |src: &str| -> Layout { syn::parse_str::<NodeInput>(src).expect("parses").layout().expect("a sub-graph") };
        assert_eq!(kind_param(&layout("a: u32 = 1")), "K");
        assert_eq!(kind_param(&layout("a: Vec<K> = v")), "Kind");
        assert_eq!(kind_param(&layout("a: u8 = 1, b: node!(c: Kind = k)")), "K");
        assert_eq!(kind_param(&layout("a: K = 1, b: node!(c: Kind = k, d: KindOf = d)")), "__LithiaKind");
    }
}
