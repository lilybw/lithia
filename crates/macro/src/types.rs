// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `lithia::types!()`: the named sub-graph types of a module, read from its file (spec §3.7, §4.3).

use std::path::Path;

use proc_macro2::{Literal, Span, TokenStream, TokenTree};
use quote::{ToTokens, format_ident, quote};
use syn::ext::IdentExt;
use syn::{Ident, Type, Visibility};

use lithia_parsing::{
    Collision, FileSites, Layout, NodeInput, NotFound, Position, Rival, Role, Site, Sub, file_sites, module_name,
    nested_name,
};

/// Why `types!()` defines nothing where it is given no file, and how rust-analyzer gives it one.
pub(crate) const NO_FILE: &str = "lithia::types!() reads its module's file for the sub-graphs it names, and was \
     given no file: rust-analyzer gives a macro its file only under its postcard protocol, with \
     `RUST_ANALYZER_USE_POSTCARD=1` in its environment (in VS Code, `\"rust-analyzer.server.extraEnv\": \
     { \"RUST_ANALYZER_USE_POSTCARD\": \"1\" }`) and a toolchain of 1.93 or later; rustc always gives it, so \
     builds are unaffected";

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

/// The types of the module of the `types!()` call at `line` and `column` among `sites`, its file's,
/// and an error for each name the module takes twice.
pub(crate) fn of_sites(sites: &FileSites, shown: &str, line: usize, column: usize) -> TokenStream {
    let (named, collisions): (Vec<Site>, Vec<Collision>) =
        match (sites.named_sites(line, column), sites.collisions(line, column)) {
            (Ok(named), Ok(collisions)) => (named, collisions),
            (Err(why), _) | (_, Err(why)) => return not_found(why, shown),
        };
    let at = |position: Position| -> String { format!("{shown}:{}:{}", position.line, position.column) };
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
        };
        out.extend(error(Span::call_site(), &message));
    }
    for site in &named {
        let Some(layout): Option<Layout> = site.input().as_ref().and_then(NodeInput::layout) else { continue };
        let name: String = site.name();
        if has_graphs(&layout) {
            let module: Ident = module_name(&name);
            let declared: Option<Position> =
                sites.declared(line, column, &module.unraw().to_string(), &site.cfgs).ok().flatten();
            if let Some(item) = declared {
                let message: String = format!(
                    "`{name}` at {} holds sub-graphs, whose types go in the module `{module}`, and this module \
                     declares `{module}` at {}",
                    at(site.position),
                    at(item)
                );
                out.extend(error(Span::call_site(), &message));
                continue;
            }
        }
        let cfgs: TokenStream = site.cfgs.iter().filter_map(|cfg: &String| cfg.parse::<TokenStream>().ok()).collect();
        let kind: Ident = kind_param(&layout);
        let context: Context<'_> = Context { cfgs: &cfgs, kind: &kind, site: site.position };
        let ident: Ident = Ident::new(&name, Span::call_site());
        let path: syn::Path = ident.clone().into();
        let mut impls: TokenStream = TokenStream::new();
        let definition: TokenStream = define(&layout, &ident, &path, &site.url(), 0, &context, &mut impls);
        out.extend(definition);
        out.extend(impls);
    }
    out
}

/// What every item of one named site's types carries: its `cfg`s, the kind parameter's name, its call.
struct Context<'a> {
    cfgs: &'a TokenStream,
    kind: &'a Ident,
    site: Position,
}

/// A `compile_error!` at `span`.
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
    layout.subs.iter().any(|sub: &Sub| matches!(sub.role, Role::Graph(_)))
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

/// The visibility a field written with `vis` at the site takes in a type `depth` modules below the
/// site's: the same reach, so a private field stays visible in the site's module.
fn widened(vis: &Visibility, depth: usize) -> TokenStream {
    if depth == 0 {
        return vis.to_token_stream();
    }
    let up: TokenStream = supers(depth);
    let Visibility::Restricted(restricted): &Visibility = vis else {
        return match vis {
            Visibility::Inherited => quote!(pub(in #up)),
            other => other.to_token_stream(),
        };
    };
    let path: &syn::Path = &restricted.path;
    let first: Option<&Ident> = path.segments.first().map(|segment: &syn::PathSegment| &segment.ident);
    match first {
        Some(first) if first == "crate" => vis.to_token_stream(),
        Some(first) if first == "self" => {
            let rest: Vec<&Ident> =
                path.segments.iter().skip(1).map(|segment: &syn::PathSegment| &segment.ident).collect();
            quote!(pub(in #up #(::#rest)*))
        }
        _ => quote!(pub(in #up::#path)),
    }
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

/// Defines the named type `name` of `layout`, `depth` modules below the site's, with its nested types in
/// a module of its own; its impls, which reach it by `path` from the site's module, go to `impls`.
fn define(
    layout: &Layout,
    name: &Ident,
    path: &syn::Path,
    route: &str,
    depth: usize,
    context: &Context<'_>,
    impls: &mut TokenStream,
) -> TokenStream {
    let Context { cfgs, kind, .. }: &Context<'_> = context;
    let module: Ident = module_name(&name.unraw().to_string());
    let mut nested_items: Vec<TokenStream> = Vec::new();
    let mut fields: Vec<TokenStream> = Vec::new();
    let mut field_types: Vec<TokenStream> = Vec::new();
    for sub in &layout.subs {
        let Sub { vis, name: sub_name, ty, role }: &Sub = sub;
        let inner: Option<Layout> = match role {
            Role::Graph(tokens) => nested(tokens),
            _ => None,
        };
        // Its type from the struct's module, and from the site's, where the impls stand.
        let (field_type, seen, doc): (TokenStream, TokenStream, String) = match inner {
            Some(inner) => {
                let inner_name: Ident = nested_name(sub_name);
                let mut inner_path: syn::Path = path.clone();
                inner_path.segments.pop();
                inner_path.segments.push(module.clone().into());
                inner_path.segments.push(inner_name.clone().into());
                let inner_route: String = format!("{route}/{}", sub_name.unraw());
                nested_items.push(define(&inner, &inner_name, &inner_path, &inner_route, depth + 1, context, impls));
                let doc: String = format!("The sub-graph `{}`.", sub_name.unraw());
                (quote!(#module::#inner_name<#kind>), quote!(#inner_path<#kind>), doc)
            }
            None => {
                let handle: TokenStream = role_type(role, kind, &untyped(ty.as_ref()));
                (handle.clone(), handle, format!("The sub-node `{}`.", sub_name.unraw()))
            }
        };
        let vis: TokenStream = widened(vis, depth);
        fields.push(quote!(#[doc = #doc] #vis #sub_name: #field_type,));
        field_types.push(seen);
    }
    let host_vis: TokenStream = if depth == 0 { TokenStream::new() } else { widened(&Visibility::Inherited, depth) };
    let host: TokenStream = role_type(&layout.host, kind, &layout.host_ty.to_token_stream());
    let doc: String = format!(
        "A named sub-graph: its host-node and sub-nodes, as the `node!` that names it makes them. \
         `{name}<Accessor>` and `{name}<Setter>` are its views."
    );
    let module_doc: String = format!("The types of the sub-graphs nested in `{name}`.");
    let nested_module: TokenStream = if nested_items.is_empty() {
        TokenStream::new()
    } else {
        quote! {
            #[doc = #module_doc]
            #cfgs
            pub mod #module {
                #[allow(unused_imports)]
                use super::*;
                #(#nested_items)*
            }
        }
    };
    impls.extend(impls_of(layout, path, route, &host, &field_types, context));
    quote! {
        #[doc = #doc]
        #cfgs
        #[allow(dead_code)]
        pub struct #name<#kind: ::lithia::Kind = ::lithia::Own> {
            #host_vis __lithia_host: #host,
            #(#fields)*
        }
        #nested_module
    }
}

/// A sub-node's type, or the stand-in for one not written, which `node!` reports at the sub-node.
fn untyped(ty: Option<&Type>) -> TokenStream {
    match ty {
        Some(ty) => ty.to_token_stream(),
        None => quote!(::lithia::__private::Untyped),
    }
}

/// The impls of the named type at `path`: its traits, the host-node's operations by what its kind's
/// handle offers, and its views; `host` and `field_types` are its fields' types with the kind `K`.
fn impls_of(
    layout: &Layout,
    path: &syn::Path,
    route: &str,
    host: &TokenStream,
    field_types: &[TokenStream],
    context: &Context<'_>,
) -> TokenStream {
    let Context { cfgs, kind: k, site }: &Context<'_> = context;
    let names: Vec<&Ident> = layout.subs.iter().map(|sub: &Sub| &sub.name).collect();
    let labels: Vec<String> = names.iter().map(|name: &&Ident| name.unraw().to_string()).collect();
    let value: &Type = &layout.host_ty;
    let shown: String = path.to_token_stream().to_string().replace(' ', "");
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

    /// The `types!()` of `source` at its first `types!`, its errors only.
    fn errors_of(source: &str) -> Vec<String> {
        let sites: FileSites = FileSites::parse(source).expect("the file parses");
        let line: usize = source.lines().position(|line: &str| line.contains("types!")).expect("a call") + 1;
        let column: usize =
            source.lines().nth(line - 1).and_then(|text: &str| text.find("lithia")).expect("a path") + 1;
        errors(of_sites(&sites, "src/a.rs", line, column))
    }

    #[test]
    fn without_a_file_types_defines_nothing_and_says_how_rust_analyzer_gives_one() {
        let expanded: TokenStream = expand(TokenStream::new(), None, "src/lib.rs", 1, 1);
        assert_eq!(errors(expanded.clone()), [NO_FILE]);
        assert!(!expanded.to_string().contains("struct"));
        assert!(NO_FILE.contains("RUST_ANALYZER_USE_POSTCARD=1") && NO_FILE.contains("1.93"));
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
    fn a_nested_field_keeps_its_reach_from_the_sites_module() {
        let vis = |text: &str, depth: usize| -> String {
            let vis: Visibility = syn::parse_str(text).expect("a visibility");
            widened(&vis, depth).to_string()
        };
        assert_eq!(vis("", 0), "");
        assert_eq!(vis("", 1), "pub (in super)");
        assert_eq!(vis("", 2), "pub (in super :: super)");
        assert_eq!(vis("pub", 2), "pub");
        assert_eq!(vis("pub(crate)", 1), "pub (crate)");
        assert_eq!(vis("pub(super)", 1), "pub (in super :: super)");
        assert_eq!(vis("pub(self)", 1), "pub (in super)");
        assert_eq!(vis("pub(in crate::a)", 1), "pub (in crate :: a)");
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
