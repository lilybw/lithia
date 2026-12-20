// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Expansion of `node!` (spec §3.1, §3.2, §4); its input is parsed by lithia-parsing.

use std::collections::HashSet;

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, format_ident, quote, quote_spanned};
use syn::parse::ParseStream;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::visit_mut::VisitMut;
use syn::{Expr, ExprAsync, ExprClosure, Ident, Pat, Token, Type, Visibility};

pub(crate) use lithia_parsing::NodeInput;
use lithia_parsing::{
    Declaration, DepPath, FieldSpec, Form, HIDDEN_OPTIONS, Hosted, Inferred, Layout, Mismatch, Missing, Named, Naming,
    OptionArg, OutputSpec, PARAM, Position, Rival, Role, Sub, Taken, field_call, handle_type, is_internal,
    is_node_macro, module_name, nested_name, nested_shown, node_call_at, role_of, type_ident, ungrouped, with_option,
    with_type,
};

use crate::captures::{Captures, Class, FieldPath, RewriteSelf};

mod emit;
mod exits;
mod hosted;
mod keyed;
mod options;
mod reads;
mod yields;

use emit::*;
use exits::*;
use hosted::*;
use keyed::*;
use options::*;
use reads::*;
use yields::*;

/// What a call's sub-graph is built as (spec §4.3).
pub(crate) enum Target {
    /// A struct local to the call, implementing `Generated` with this naming and carrying these attributes, the
    /// ecosystem's; a leaf's naming, with none, builds no struct.
    Local(Naming, TokenStream),
    /// The named type `types!()` defines, by its path from the call's module; `unit` where its
    /// host-node holds `()` as no own type is written.
    Named {
        /// The type's path from the call's module.
        path: syn::Path,
        /// Whether its host-node holds `()` for want of a type written, `|ins|: T`.
        unit: bool,
        /// What its file says each field holds (spec §4.3); `None` for a nested sub-graph, whose outer `node!`
        /// checks its fields.
        fields: Option<Vec<Inferred>>,
        /// Its name and node path, which its site carries.
        naming: Naming,
    },
}

impl Target {
    /// Whether the sub-graph is built as a named type.
    fn is_named(&self) -> bool {
        matches!(self, Target::Named { .. })
    }

    /// The name and node path of the call, which its site carries, whatever it is built as (spec §4.3).
    pub(super) fn naming(&self) -> &Naming {
        match self {
            Target::Local(naming, _) | Target::Named { naming, .. } => naming,
        }
    }

    /// Whether the sub-graph is named and its host-node holds `()`, which its body's value must be.
    fn unit_host(&self) -> bool {
        matches!(self, Target::Named { unit: true, .. })
    }
}

/// The message for a named site whose module does not call `types!()`, after the name and what it names.
const NO_TYPES: &str =
    "type, which `lithia::types!()` defines for its module; add `lithia::types!();` among this module's items";

/// Why a named site's tokens are not its file's: a macro rewrote them, or a `macro_rules!` body writes the call.
fn mismatch(Mismatch { name, in_macro, returned }: Mismatch, what: &str) -> String {
    match in_macro {
        Some(rules) => format!(
            "`{name}` cannot name this {what}: it stands in the body of `macro_rules! {rules}`, which \
             `lithia::types!()` does not read; write the `let` that names the type, and its `node!`, where the macro \
             is called, among its input, or leave the `let` unannotated"
        ),
        // A function's value has no `let` to leave unannotated.
        None => format!(
            "`{name}` cannot name this {what}: its tokens are not those its file has here, as where a macro around \
             the call rewrites them, so `lithia::types!()` cannot define its type; write the call where no macro \
             rewrites it{}",
            if returned { "" } else { ", or leave its `let` unannotated" }
        ),
    }
}

/// The full node path of `path`, its part after `module_path!()`: joined to it by `::`, or with nothing where `path`
/// has no item, as the fallback's `@L3C9` (spec §4.3).
pub(crate) fn full_path(path: &str) -> TokenStream {
    let joint: &str = if path.starts_with('@') { "" } else { "::" };
    quote!(::core::concat!(::core::module_path!(), #joint, #path))
}

/// The module `types!()` defines its types in, which `pub use self::lithia_types::*;` brings into its own
/// (spec §4.3).
pub(crate) const TYPES_MODULE: &str = "lithia_types";

/// Gives a call's naming from its input's tokens, read from its file, for a leaf if the flag says so; `Mismatch`
/// for a named sub-graph whose tokens are not the file's.
pub(crate) type NameOf = fn(&str, bool) -> Result<Naming, Mismatch>;

/// Gives the attributes lithia's ecosystem adds to a struct local to a call, which the crate's dependencies ask
/// for: those for every view, as the struct stands for its views too (spec §4.3).
pub(crate) type Ecosystem = fn() -> TokenStream;

/// Why `node!` refuses a named site, from what its file says: no `types!()`, or what takes its name or node path
/// before it (spec §4.3, §4.6); `what` is "sub-graph" or "node".
fn refusal(named: &Named, path: &str, what: &str) -> Option<String> {
    let Named { name, declared, taken, missing, differs, namer, handle, .. }: &Named = named;
    // The module's own alias or import of the name says what it is and how to mend it (spec §4.6).
    let place = |p: Position| -> String { format!("line {}, column {}", p.line, p.column) };
    if let Some(message) = named.declared_here("this `node!`", &place) {
        return Some(message);
    }
    // How a `let` or a return type names the type taken, `Pos` or one of its views' or trait's, for a message.
    let names = |taken: &str, by: &str| -> String { if taken == by { "it".to_owned() } else { format!("`{by}`") } };
    // An item is said with what it is, "the struct `Pos`"; an import as its name.
    let kind: String = match taken.as_ref().and_then(|taken: &Taken| taken.declaration.as_ref()) {
        Some(declaration @ (Declaration::Alias(_) | Declaration::Item(_))) => format!("{} ", declaration.what()),
        _ => String::new(),
    };
    let clash = |taken: &str, verb: &str, p: &Position| -> String {
        format!(
            "lithia generates the type `{taken}` for this `node!`, whose {namer} names {}, and this module {verb} \
             {kind}`{taken}` at {}; rename one of the two",
            names(taken, name),
            place(*p)
        )
    };
    // A leaf's handle may be written in place of the name, where `types!()` is missing.
    let or_handle: String = handle.as_ref().map_or_else(String::new, |handle: &String| {
        format!(", or write the handle in place of `{name}`, as {}", named.in_place(handle))
    });
    let rival_namer: &str = taken.as_ref().map_or("", |taken: &Taken| taken.namer);
    let taken: Option<(&str, &Rival, Option<&str>)> =
        taken.as_ref().map(|taken: &Taken| (taken.name.as_str(), &taken.rival, taken.by.as_deref()));
    match (declared, taken) {
        (false, _) => Some(match missing {
            Missing::Module => format!("`{name}` names this {what}'s {NO_TYPES}{or_handle}"),
            // A file `include!`d into a module takes that module's types (spec §4.3).
            Missing::Includer(place) => format!(
                "`{name}` names this {what}'s type, which `lithia::types!()` defines for the module that includes \
                 this file, at {place}; add `lithia::types!();` to that module"
            ),
            Missing::Generated => format!(
                "`{name}` names this {what}'s type, which `lithia::types!()` defines for the module that includes \
                 this file; add `lithia::types!();` to that module, or to this file"
            ),
            // Each module that includes the file takes its types from its own `types!()` (spec §4.3).
            Missing::Includers { lacking, declaring } => format!(
                "`{name}` names this {what}'s type, and two modules include this file: the one at {declaring}, whose \
                 `lithia::types!()` defines it, and the one at {lacking}, which calls no `lithia::types!()`; add \
                 `lithia::types!();` to that module"
            ),
        }),
        (true, None) if differs.is_some() => differs.clone(),
        (true, Some((taken, Rival::Item(p), _))) => Some(clash(taken, "declares", p)),
        (true, Some((taken, Rival::Import(p), _))) => Some(clash(taken, "imports", p)),
        (true, Some((taken, Rival::Site(p), by))) if taken == name && by == Some(taken) => Some(format!(
            "`{name}` already names the `node!` at line {}, column {} of this file; name this one apart",
            p.line, p.column
        )),
        (true, Some((taken, Rival::Site(p), by))) => Some(format!(
            "lithia generates the type `{taken}` for this `node!`, whose {namer} names {}, and for the `node!` at line \
             {}, column {} of this file, whose {rival_namer} names {}; name one of the two apart",
            names(taken, name),
            p.line,
            p.column,
            names(taken, by.unwrap_or(taken))
        )),
        (true, Some((_, Rival::Path(p), _))) => Some(format!(
            "the sub-graph at line {}, column {} of this file takes this one's node path, `{path}`; bind one by \
             another name",
            p.line, p.column
        )),
        (true, None) => None,
    }
}

/// What the sub-graph of `input` is built as: the type its `__lithia_type` option or its site names, else a struct of
/// its own, named by its `__lithia_name` option or its site, which `name` reads from its file, carrying `ecosystem`'s (spec §4.3).
fn target(input: &NodeInput, resolved: &Resolved, name: NameOf, ecosystem: Ecosystem) -> syn::Result<Target> {
    let unit: bool = input.ty.is_none();
    let at: Span = Span::call_site();
    let read = || -> syn::Result<Naming> {
        name(&input.tokens, false).map_err(|why: Mismatch| syn::Error::new(at, mismatch(why, "sub-graph")))
    };
    if let Some(path) = &resolved.named {
        // Its outer `node!` gives its name and node path with its type.
        let naming: Naming = match &resolved.naming {
            Some(naming) => naming.clone(),
            None => read()?,
        };
        return Ok(Target::Named { path: path.clone(), unit, fields: None, naming });
    }
    if let Some(naming) = &resolved.naming {
        return Ok(Target::Local(naming.clone(), ecosystem()));
    }
    let naming: Naming = read()?;
    let Some(named) = &naming.named else { return Ok(Target::Local(naming, ecosystem())) };
    if let Some(message) = refusal(named, &naming.path, "sub-graph") {
        return Err(syn::Error::new(at, message));
    }
    // The type is built by its path in the hidden module, which no import of the module can make ambiguous.
    let module: Ident = Ident::new(TYPES_MODULE, at);
    let ident: Ident = type_ident(&named.name, at);
    let fields: Option<Vec<Inferred>> = Some(named.fields.clone());
    Ok(Target::Named { path: syn::parse_quote!(self::#module::#ident), unit, fields, naming })
}

/// A leaf's name and node path: those its outer `node!` gives a field's node, else its site's, read from its file; a
/// leaf its `let` names, `let b: Bar = node!(5u32)`, is checked by what its file says (spec §4.3, §4.6).
fn leaf_naming(input: &NodeInput, form: &Form<'_>, resolved: &Resolved, name: NameOf) -> syn::Result<Naming> {
    if let Some(naming) = &resolved.naming {
        return Ok(naming.clone());
    }
    let naming: Naming = match name(&input.tokens, true) {
        Ok(naming) => naming,
        Err(why) => return Err(syn::Error::new(Span::call_site(), mismatch(why, "node"))),
    };
    let Some(named) = &naming.named else { return Ok(naming) };
    // Its module defines the type, nothing else takes its name, and its value says its type.
    if let Some(message) = refusal(named, &naming.path, "node") {
        return Err(syn::Error::new(Span::call_site(), message));
    }
    let error: Option<&String> = named
        .fields
        .iter()
        .find(|leaf: &&Inferred| leaf.path.is_empty())
        .and_then(|leaf: &Inferred| leaf.error.as_ref());
    let Some(error) = error else { return Ok(naming) };
    // The error stands at the value, or at the closure's parameters or the block's `async`.
    let at: TokenStream = match form {
        Form::Derived(closure) => {
            let (asyncness, capture): (&Option<Token![async]>, &Option<Token![move]>) =
                (&closure.asyncness, &closure.capture);
            let inputs: &syn::punctuated::Punctuated<Pat, Token![,]> = &closure.inputs;
            let (or1, or2): (&Token![|], &Token![|]) = (&closure.inputs_begin, &closure.inputs_end);
            quote!(#asyncness #capture #or1 #inputs #or2)
        }
        Form::AsyncSource(block) => {
            let ExprAsync { async_token, capture, .. }: &ExprAsync = block;
            quote!(#async_token #capture)
        }
        _ => input.value.to_token_stream(),
    };
    Err(syn::Error::new_spanned(at, error))
}

/// Wraps the tail of a named sub-graph's body, whose host-node holds `()` as no type is written, so a
/// tail of another type is refused at the tail with what to write instead (spec §4.3, §4.6).
fn unit_tail(stmts: &mut [syn::Stmt]) {
    let Some(syn::Stmt::Expr(tail, None)) = stmts.last_mut() else { return };
    // `()` holds `()`, and so does a block whose statements all end in `;`, as an `emit` lowered already does.
    let unit: bool = match &*tail {
        Expr::Tuple(tuple) => tuple.elems.is_empty(),
        Expr::Block(block) => !matches!(block.block.stmts.last(), Some(syn::Stmt::Expr(_, None))),
        _ => false,
    };
    if unit {
        return;
    }
    // The check's own tokens are the macro's, placed at the tail, so lints of the user's code pass them by.
    let at: Span = Span::mixed_site().located_at(tail.span());
    let check: TokenStream = quote_spanned!(at=> ::lithia::__private::unit_host);
    *tail = Expr::Verbatim(quote_spanned!(at=> {
        #[allow(unreachable_code)]
        #check(#tail);
    }));
}

/// Refuses each sub-node of a named sub-graph, nested ones' included, whose handle or type its file does not
/// say, at its name: why and the fix where its value was followed, else the typed spelling (spec §4.3, §4.6).
fn untyped(layout: &Layout, errors: &mut Option<syn::Error>) {
    for sub in &layout.subs {
        if let Some(inner) = &sub.nested {
            untyped(inner, errors);
            continue;
        }
        let Sub { name, ty, role, error, .. }: &Sub = sub;
        let message: String = match error {
            Some(error) => error.clone(),
            None if ty.is_some() || matches!(role, Role::Graph(_) | Role::Named(_)) => continue,
            None if layout.fields => format!("a named sub-graph's fields spell their types: `{name}: Type = …`"),
            None => format!("a named sub-graph's outputs spell their types: `{name}: Type`"),
        };
        combine(errors, syn::Error::new_spanned(name, message));
    }
}

/// Expands `input`; `name` gives its sub-graph type's naming from the input's tokens, if it makes one, and
/// `ecosystem` the attributes of a struct of its own.
pub(crate) fn expand(input: NodeInput, name: NameOf, ecosystem: Ecosystem) -> syn::Result<TokenStream> {
    let form: Form<'_> = input.form()?;
    let resolved: Resolved = resolve_options(&input, &form)?;
    // A leaf builds no type: its naming names its site, and checks a type its `let` names.
    let target: Target = match &input.hosted {
        Some(_) => target(&input, &resolved, name, ecosystem)?,
        None => Target::Local(leaf_naming(&input, &form, &resolved, name)?, TokenStream::new()),
    };
    let unit: Type = syn::parse_quote!(());
    let mut own_type: Option<&Type> = input.ty.as_ref();
    if target.is_named()
        && let Some(mut layout) = input.layout()
    {
        // The site's `node!` checks every field, its nested sub-graphs' too, by what the file says of each.
        if let Target::Named { fields: Some(fields), .. } = &target {
            layout.infer(fields);
            let mut errors: Option<syn::Error> = None;
            untyped(&layout, &mut errors);
            if let Some(errors) = errors {
                return Err(errors);
            }
        }
        // A named type's host-node holds `()` where its own type is not written (spec §4.3).
        own_type = own_type.or(Some(&unit));
    }
    let target: &Target = &target;
    let site: TokenStream = site(&input.tokens, target.naming());
    let chains: Chains = Chains::of(&resolved);
    let Chains { bind, create: options, same: same_options }: &Chains = &chains;
    // Without `init`, `K::default()`, or a compile error naming `init` when `K` has none (spec §4.4).
    let init: TokenStream = match &resolved.init {
        Some(init) => init.to_token_stream(),
        None => quote!(<_ as ::lithia::__private::InitDefault>::__lithia_init()),
    };
    let key: Option<&KeyArg> = resolved.key.as_ref();
    // A bare name may be a function to call, any other value a future to await, and a value in
    // parentheses is taken as it is (spec §3.1); the value's type decides between the first two.
    let probe: Option<TokenStream> = match &form {
        Form::Source(value) => match ungrouped(value) {
            Expr::Paren(_) => None,
            Expr::Path(_) => Some(quote!(::lithia::__private::Named)),
            _ => Some(quote!(::lithia::__private::Valued)),
        },
        _ => None,
    };
    // A node given as the value keeps its own options, so giving it options is refused (spec §3.1); the name and the
    // type a field's node is given by its outer `node!` are none of them.
    let outer = |option: &OptionArg| -> bool { option.name == "__lithia_name" || option.name == "__lithia_holds" };
    let given: TokenStream = if input.options.iter().all(outer) {
        quote!(::lithia::__private::NoOptions)
    } else {
        quote!(::lithia::__private::GivenOptions)
    };
    let kind: TokenStream = quote! {{
        #[allow(unused_imports)]
        use ::lithia::__private::{
            SourceViaAwait as _, SourceViaCall as _, SourceViaCallAwait as _, SourceViaNode as _, SourceViaValue as _,
        };
        (&&&&&#probe(&__lithia_raw)).__lithia_kind()
    }};
    // A typed field's value takes the type its field writes where its own is still open, before `kind` reads it, so
    // `z: String = "z".into()` infers it; a function, a future or a node keeps its own (spec §3.7).
    let holds: TokenStream = match &resolved.holds {
        Some(holds) => quote! {{
            #[allow(unused_imports)]
            use ::lithia::__private::{HoldsViaOther as _, HoldsViaSame as _};
            (&&::lithia::__private::Holds(&__lithia_raw, #holds)).__lithia_holds();
        }},
        None => TokenStream::new(),
    };
    let expansion: TokenStream = match (form, key) {
        (Form::Source(value), None) if probe.is_none() => {
            let value: &Expr = unparenthesized(value);
            quote! {{
                #site
                ::lithia::__private::source(&__LITHIA_SITE, #value, #options)
            }}
        }
        (Form::Source(value), None) => {
            let init_arg: TokenStream = match &resolved.init {
                Some(init) => quote!(::lithia::__private::GivenInit(|| #init)),
                None => quote!(::lithia::__private::NoInit),
            };
            quote! {{
                #site
                let __lithia_raw = #value;
                #holds
                let __lithia_made = #kind.__lithia_make(__lithia_raw, #init_arg);
                __lithia_made.__lithia_source(&__LITHIA_SITE, #given, #options)
            }}
        }
        (Form::Source(value), Some(key)) => {
            let value: TokenStream = match &probe {
                Some(_) => quote!({
                    let __lithia_raw = #value;
                    #holds
                    ::lithia::__private::KeyedSource::__lithia_keyed(#kind, __lithia_raw)
                }),
                None => unparenthesized(value).to_token_stream(),
            };
            let key_value: TokenStream = key.value();
            let key_ref: TokenStream = key.lookup();
            let body: TokenStream = lookup_or_create(
                quote!(::lithia::__private::reclaim_source(#key_ref, &__lithia_shape, &__lithia_probe)),
                quote!(source),
                same_options,
                quote!(::lithia::__private::source(&__LITHIA_SITE, __lithia_value, #options)),
            );
            quote! {{
                #site
                let __lithia_key = #key_value;
                #bind
                let __lithia_value = #value;
                let __lithia_probe = {
                    #[allow(unused_imports)]
                    use ::lithia::__private::{ProbeViaArc as _, ProbeViaEq as _, ProbeViaHandle as _, ProbeViaOpaque as _};
                    (&&&&::lithia::__private::Probed(&__lithia_value)).__lithia_probe()
                };
                let __lithia_probes: [&dyn ::lithia::__private::Probe; 0] = [];
                #body
            }}
        }
        (Form::SourceHost(..) | Form::Fields(_), Some(key)) => {
            return Err(syn::Error::new_spanned(
                key.span_token(),
                "`key` does not apply to a node with outputs or fields yet",
            ));
        }
        (Form::SourceHost(outputs, block), None) => expand_source_host(outputs, block, &site, &chains, target)?,
        (Form::Fields(fields), None) => expand_fields(fields, &site, &chains, target)?,
        (Form::AsyncSource(block), key) => {
            let outputs: Option<&[OutputSpec]> = input.hosted.as_ref().and_then(Hosted::outputs);
            expand_async_source(block, &site, &init, &chains, key, outputs, target)?
        }
        (Form::Derived(closure), key) => {
            let outputs: Option<&[OutputSpec]> = input.hosted.as_ref().and_then(Hosted::outputs);
            let (paths, plain): (&[DepPath], Option<&Vec<String>>) = (&input.paths, input.plain.as_ref());
            expand_derived(closure, &site, &init, &chains, key, paths, plain, own_type, outputs, target)?
        }
    };
    Ok(hygienic(expansion))
}

/// The naming tests give every call, as no file is read outside a macro: the fallback at 1:1.
#[cfg(test)]
pub(crate) fn fixed_naming(_: &str, _: bool) -> Result<Naming, Mismatch> {
    Ok(Naming::fallback(1, 1))
}

/// The ecosystem tests give every call: none, as where the crate depends on none of its crates.
#[cfg(test)]
pub(crate) fn no_ecosystem() -> TokenStream {
    TokenStream::new()
}

/// The ecosystem of a crate that depends on linbo, renamed `schema` and built by the feature `schema`, as an
/// unnamed sub-graph's struct carries it.
#[cfg(test)]
pub(crate) fn schema_ecosystem() -> TokenStream {
    crate::carried::every_view(&schema_attributes())
}

/// The attributes the ecosystem asks of a crate that depends on linbo, renamed `schema` and built by the feature
/// `schema`.
#[cfg(test)]
pub(crate) fn schema_attributes() -> Vec<lithia_ecosystem::Attribute> {
    let manifest: &str = "[dependencies]\nschema = { package = \"linbo\", version = \"0.1\", optional = true }\n";
    lithia_ecosystem::attributes(manifest, None).expect("TOML")
}

/// The naming tests give a call a `let` names `Pos`, in a module whose `types!()` defines it.
#[cfg(test)]
pub(crate) fn named_naming(_: &str, _: bool) -> Result<Naming, Mismatch> {
    let named: Named = Named {
        name: "Pos".to_owned(),
        declared: true,
        missing: Missing::Module,
        taken: None,
        fields: Vec::new(),
        differs: None,
        namer: "`let`",
        bound: Some("pos".to_owned()),
        handle: None,
    };
    Ok(Naming { name: "Pos".to_owned(), path: "make@pos".to_owned(), named: Some(named) })
}

/// A value without the parentheses that keep it as it is, which would only draw `unused_parens`.
fn unparenthesized(value: &Expr) -> &Expr {
    match ungrouped(value) {
        Expr::Paren(paren) => &paren.expr,
        _ => value,
    }
}

/// Gives the expansion's own names mixed-site hygiene where they stand: the user's code, which
/// cannot write them, cannot reach them either, and every use the expansion makes still does.
fn hygienic(tokens: TokenStream) -> TokenStream {
    tokens
        .into_iter()
        .map(|tree: proc_macro2::TokenTree| match tree {
            proc_macro2::TokenTree::Ident(mut ident) if is_internal(&ident) => {
                ident.set_span(Span::mixed_site().located_at(ident.span()));
                proc_macro2::TokenTree::Ident(ident)
            }
            proc_macro2::TokenTree::Group(group) => {
                let mut rebuilt: proc_macro2::Group =
                    proc_macro2::Group::new(group.delimiter(), hygienic(group.stream()));
                rebuilt.set_span(group.span());
                proc_macro2::TokenTree::Group(rebuilt)
            }
            other => other,
        })
        .collect()
}

fn expand_async_source(
    block: &ExprAsync,
    site: &TokenStream,
    init: &TokenStream,
    chains: &Chains,
    key: Option<&KeyArg>,
    outputs: Option<&[OutputSpec]>,
    target: &Target,
) -> syn::Result<TokenStream> {
    let options: &TokenStream = &chains.create;
    let generator: bool = scan_yields(|scan: &mut YieldScan| scan.visit_block(&block.block))?;
    let moved: bool = block.capture.is_some();
    let mut body: syn::Block = block.block.clone();
    if generator {
        LowerYield.visit_block_mut(&mut body);
    }
    lower_emits(
        &mut body,
        outputs,
        first_yield(&Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block: block.block.clone() })),
        key,
    )?;
    let Analysis { names, classes, self_class }: Analysis = analyse_block(&block.block);
    let probed: TokenStream = probes(&names, self_class.is_some());
    let self_class: Option<Class> = self_class.filter(|_: &Class| !moved);
    let uses_self: bool = self_class.is_some();
    let takes: Vec<TokenStream> = names
        .iter()
        .zip(&classes)
        .map(|(ident, class): (&Ident, &Class)| capture_take(ident, class, moved, false))
        .collect();
    let self_capture: TokenStream = self_class.as_ref().map(self_clone).unwrap_or_default();
    // The block's statements are spliced after the rebinding, so a one-expression block does not trip `unused_braces`.
    if uses_self {
        RewriteSelf.visit_block_mut(&mut body);
    }
    if outputs.is_some() && target.unit_host() {
        unit_tail(&mut body.stmts);
    }
    let stmts: &[syn::Stmt] = &body.stmts;
    let body_tokens: TokenStream = quote!(#(#stmts)*);
    // A block without `move` sees its clones by reference, as every body does; a `move` block runs
    // once and owns what it moved in, so it can consume it.
    let mut shared: Vec<Ident> = if moved { Vec::new() } else { names };
    if uses_self {
        shared.push(format_ident!("__self"));
    }
    let rebind: TokenStream = by_reference(&shared);
    let begin: TokenStream = session_begin();
    let end: TokenStream = session_end();
    let call: TokenStream = if let Some(outputs) = outputs {
        // A named type's source host-node holds `()`, which its block's output must be (spec §4.3).
        let ty: Option<TokenStream> = (target.is_named() || never_completes(&block.block.stmts)).then(|| quote!(()));
        let future: TokenStream = typed_future(ty, quote!(async move { #rebind #body_tokens }));
        let tokens: TokenStream = out_tokens(outputs);
        let decls: TokenStream = declarations(outputs, &HashSet::new(), true);
        let sub_graph: TokenStream = output_sub_graph(outputs, true, target);
        quote! {
            #tokens
            let __lithia_host = ::lithia::__private::source_host_async(
                &__LITHIA_SITE,
                &__lithia_captured,
                #init,
                #future,
                #options,
                #decls,
            );
            #sub_graph
        }
    } else if generator {
        quote! {
            ::lithia::__private::source_gen(
                &__LITHIA_SITE,
                &__lithia_captured,
                #init,
                move |__lithia_y: ::lithia::__private::Yielder<_>| async move { #rebind #body_tokens },
                #options,
            )
        }
    } else {
        let ty: Option<TokenStream> = never_completes(&block.block.stmts).then(|| quote!(()));
        let future: TokenStream = typed_future(ty, quote!(async move { #rebind #body_tokens }));
        quote! {
            ::lithia::__private::source_async(
                &__LITHIA_SITE,
                &__lithia_captured,
                #init,
                #future,
                #options,
            )
        }
    };
    let create: TokenStream = quote! {
        #begin
        #(#takes)*
        #self_capture
        #end
        #call
    };
    let Some(key) = key else {
        return Ok(quote! {{
            #site
            #create
        }});
    };
    let key_value: TokenStream = key.value();
    let key_ref: TokenStream = key.lookup();
    let body: TokenStream = lookup_or_create(
        quote!(::lithia::__private::reclaim_source_async(#key_ref, &__lithia_shape, &__lithia_probes)),
        quote!(source),
        &chains.same,
        create,
    );
    let bind: &TokenStream = &chains.bind;
    Ok(quote! {{
        #site
        let __lithia_key = #key_value;
        #bind
        #probed
        #body
    }})
}

/// The handle a dependency path names, as the body would write it, and the span an error about it points at: `b.c`,
/// or `b.node.state()` and `b.c.node.error()`, a reader (spec §3.4, §3.7 rule 7).
fn path_handle(path: &DepPath) -> (TokenStream, Span) {
    let base: &Ident = &path.base;
    let node: TokenStream = match &path.field {
        Some(field) => quote_spanned!(field.span()=> #base.#field),
        None => quote!(#base),
    };
    match &path.part {
        Some((_, method)) => (quote_spanned!(method.span()=> #node.node.#method()), method.span()),
        None => (node, path.field.as_ref().map_or(base.span(), Ident::span)),
    }
}

#[allow(clippy::too_many_arguments)]
fn expand_derived(
    closure: &ExprClosure,
    site: &TokenStream,
    init: &TokenStream,
    chains: &Chains,
    key: Option<&KeyArg>,
    paths: &[DepPath],
    plain: Option<&Vec<String>>,
    host: Option<&Type>,
    outputs: Option<&[OutputSpec]>,
    target: &Target,
) -> syn::Result<TokenStream> {
    let options: &TokenStream = &chains.create;
    // Dependencies: plain identifiers and outputs' paths, each once (spec §4.1, §3.7 rule 7).
    let mut params: Vec<Ident> = Vec::new();
    let mut checks: Vec<TokenStream> = Vec::new();
    let mut names: HashSet<String> = HashSet::new();
    let mut errors: Option<syn::Error> = None;
    for input in &closure.inputs {
        let named: Option<&Ident> = param_ident(input).filter(|ident: &&Ident| names.insert(ident.to_string()));
        let Some(ident) = named else {
            combine(&mut errors, syn::Error::new_spanned(input, PARAM));
            continue;
        };
        if let Some(ty) = param_type(input) {
            checks.push(quote_spanned!(ty.span()=> let _: &#ty = &#ident;));
        }
        params.push(ident.clone());
    }
    if let Some(errors) = errors {
        return Err(errors);
    }
    // A parameter that only binds outputs' paths is no dependency of its own; each path is one, and
    // a name written plain as well is one too (spec §3.7 rule 7).
    let plain: HashSet<String> = match plain {
        Some(plain) => plain.iter().cloned().collect(),
        None => params.iter().map(Ident::to_string).collect(),
    };
    // Each handle is taken at its parameter, so an error that it cannot be read points there.
    let mut handles: Vec<TokenStream> = params
        .iter()
        .filter(|param: &&Ident| plain.contains(&param.to_string()))
        .map(|param: &Ident| quote_spanned!(param.span()=> ::lithia::__private::node_ref(&#param)))
        .collect();
    for path in paths {
        let (handle, span): (TokenStream, Span) = path_handle(path);
        handles.push(quote_spanned!(span=> ::lithia::__private::node_ref(&#handle)));
    }
    let count: usize = handles.len();
    // A renamed output, state or error is a handle of its own, which a `move` body may take over (spec §3.4,
    // §3.7 rule 7). All are bound at once after the dependencies, so a new name may be any dependency's, `|b.c as b|`.
    let (names, values): (Vec<&Ident>, Vec<TokenStream>) = paths
        .iter()
        .filter_map(|path: &DepPath| -> Option<(&Ident, TokenStream)> {
            let rename: &Ident = path.rename.as_ref()?;
            let (handle, _): (TokenStream, Span) = path_handle(path);
            // A state's or an error's reader is made anew; an output's handle is cloned.
            let value: TokenStream = match path.part {
                Some(_) => quote_spanned!(rename.span()=> #handle),
                None => quote_spanned!(rename.span()=> ::core::clone::Clone::clone(&#handle)),
            };
            Some((rename, value))
        })
        .unzip();
    let renames: TokenStream =
        if names.is_empty() { TokenStream::new() } else { quote!(let (#(#names,)*) = (#(#values,)*);) };
    let deps: TokenStream = quote! {
        let __lithia_deps: [::lithia::__private::NodeHandle; #count] = [#(#handles),*];
        #renames
    };

    let is_async: bool = closure.asyncness.is_some();
    let moved: bool = closure.capture.is_some();
    let generator: bool = scan_yields(|scan: &mut YieldScan| scan.visit_expr(&closure.body))?;
    // A body in parentheses, as a struct literal must be (spec §3.7), is spliced without them.
    let mut body: Expr = match ungrouped(&closure.body) {
        Expr::Paren(paren) => (*paren.expr).clone(),
        _ => (*closure.body).clone(),
    };
    DerefReads::new(&plain, paths).visit_expr_mut(&mut body);
    if generator {
        LowerYield.visit_expr_mut(&mut body);
    }
    let never: HashSet<String> =
        if is_async || generator { HashSet::new() } else { never_pending(&top_stmts(&closure.body)) };
    lower_emits_expr(&mut body, outputs, first_yield(&closure.body), key)?;

    let Analysis { names: captured, classes, self_class }: Analysis = analyse(&closure.body);
    let uses_self: bool = self_class.is_some();
    let probed: TokenStream = probes(&captured, uses_self);
    // A keyed node is looked up first, so a reclaimed one with equal captures clones nothing.
    let wrap = |create: TokenStream| -> TokenStream {
        let Some(key) = key else {
            return quote! {{
                #site
                #deps
                #(#checks)*
                #create
            }};
        };
        let key_value: TokenStream = key.value();
        let key_ref: TokenStream = key.lookup();
        let body: TokenStream = lookup_or_create(
            quote!(::lithia::__private::reclaim_derived(#key_ref, &__lithia_shape, &__lithia_deps, &__lithia_probes)),
            quote!(derived),
            &chains.same,
            create,
        );
        let bind: &TokenStream = &chains.bind;
        quote! {{
            #site
            #deps
            #(#checks)*
            let __lithia_key = #key_value;
            #bind
            #probed
            #body
        }}
    };
    let takes: Vec<TokenStream> = captured
        .iter()
        .zip(&classes)
        .map(|(ident, class): (&Ident, &Class)| {
            let dependency: bool = params.iter().any(|param: &Ident| param == ident);
            capture_take(ident, class, moved, dependency)
        })
        .collect();
    let begin: TokenStream = session_begin();
    let end: TokenStream = session_end();
    if uses_self && !moved {
        RewriteSelf.visit_expr_mut(&mut body);
    }
    // An async body's value is its future's output, which the closure's type cannot name: it is
    // taken as the node's own type where it stands, so a mismatch points at it (spec §3.7).
    if let (Some(ty), true, false) = (host, is_async, generator) {
        typed_tail(&mut body, ty);
    }
    if target.unit_host()
        && let Expr::Block(block) = &mut body
    {
        unit_tail(&mut block.block.stmts);
    }
    let mut body_tokens: TokenStream = body.to_token_stream();
    {
        // Spliced after the rebinding, so a one-expression block does not trip `unused_braces`.
        if let Expr::Block(block) = &body
            && block.attrs.is_empty()
            && block.label.is_none()
        {
            let stmts: &[syn::Stmt] = &block.block.stmts;
            body_tokens = quote!(#(#stmts)*);
        }
    }
    let self_capture: TokenStream = match (&self_class, moved) {
        (Some(class), false) => self_clone(class),
        _ => TokenStream::new(),
    };

    if !is_async && !generator {
        // Synchronous body: captures live in the closure, which lives in one Arc; each run sees
        // them by reference, as every other body form does.
        let mut shared: Vec<Ident> = captured;
        if uses_self && !moved {
            shared.push(format_ident!("__self"));
        }
        let rebind: TokenStream = by_reference(&shared);
        // The node's own type, `|…|: T`, is the closure's, so a body of another type is a mismatch at its value.
        let closure_tokens: TokenStream = match (&closure.output, host) {
            (syn::ReturnType::Type(arrow, ty), _) => quote!(move || #arrow #ty { #rebind #body_tokens }),
            (syn::ReturnType::Default, Some(ty)) => quote!(move || -> #ty { #rebind #body_tokens }),
            (syn::ReturnType::Default, None) => quote!(move || { #rebind #body_tokens }),
        };
        let call: TokenStream = match outputs {
            Some(outputs) => {
                let tokens: TokenStream = out_tokens(outputs);
                let decls: TokenStream = declarations(outputs, &never, true);
                let sub_graph: TokenStream = output_sub_graph(outputs, false, target);
                quote! {
                    #tokens
                    let __lithia_host = ::lithia::__private::derived_host(
                        &__LITHIA_SITE, &__lithia_deps, &__lithia_captured, #init, #closure_tokens, #options, #decls,
                    );
                    #sub_graph
                }
            }
            None => quote! {
                ::lithia::__private::derived(&__LITHIA_SITE, &__lithia_deps, &__lithia_captured, #init, #closure_tokens, #options)
            },
        };
        return Ok(wrap(quote! {
            #begin
            #(#takes)*
            #self_capture
            #end
            #call
        }));
    }

    // Async bodies and generators: captures live in one Arc, cloned once per run.
    let mut kept: Vec<Ident> = captured;
    if uses_self && !moved {
        kept.push(format_ident!("__self"));
    }
    let unpacked: TokenStream = unpack(&kept);
    let call: TokenStream = if generator {
        // A generator's `-> T`, or its own type `: T`, is the type of its items.
        let item: TokenStream = match (&closure.output, host) {
            (syn::ReturnType::Type(_, ty), _) => ty.to_token_stream(),
            (syn::ReturnType::Default, Some(ty)) => ty.to_token_stream(),
            (syn::ReturnType::Default, None) => quote!(_),
        };
        quote! {
            ::lithia::__private::derived_gen(
                &__LITHIA_SITE,
                &__lithia_deps,
                &__lithia_captured,
                #init,
                move |__lithia_y: ::lithia::__private::Yielder<#item>| {
                    let __lithia_caps = ::std::sync::Arc::clone(&__lithia_caps);
                    async move {
                        #unpacked
                        #body_tokens
                    }
                },
                #options,
            )
        }
    } else if let Some(outputs) = outputs {
        let ty: Option<TokenStream> = match host {
            Some(ty) => Some(ty.to_token_stream()),
            None => never_completes(&body_stmts(&closure.body)).then(|| quote!(())),
        };
        let future: TokenStream = typed_future(ty, quote!(async move { #unpacked #body_tokens }));
        let tokens: TokenStream = out_tokens(outputs);
        let decls: TokenStream = declarations(outputs, &HashSet::new(), true);
        let sub_graph: TokenStream = output_sub_graph(outputs, false, target);
        quote! {
            #tokens
            let __lithia_host = ::lithia::__private::derived_host_async(
                &__LITHIA_SITE,
                &__lithia_deps,
                &__lithia_captured,
                #init,
                move || {
                    let __lithia_caps = ::std::sync::Arc::clone(&__lithia_caps);
                    #future
                },
                #options,
                #decls,
            );
            #sub_graph
        }
    } else {
        let ty: Option<TokenStream> = match (&closure.output, host) {
            (syn::ReturnType::Type(_, ty), _) => Some(ty.to_token_stream()),
            (syn::ReturnType::Default, Some(ty)) => Some(ty.to_token_stream()),
            (syn::ReturnType::Default, None) => never_completes(&body_stmts(&closure.body)).then(|| quote!(())),
        };
        let future: TokenStream = typed_future(ty, quote!(async move { #unpacked #body_tokens }));
        quote! {
            ::lithia::__private::derived_async(
                &__LITHIA_SITE,
                &__lithia_deps,
                &__lithia_captured,
                #init,
                move || {
                    let __lithia_caps = ::std::sync::Arc::clone(&__lithia_caps);
                    #future
                },
                #options,
            )
        }
    };
    Ok(wrap(quote! {
        #begin
        #(#takes)*
        #self_capture
        #end
        let __lithia_caps = ::std::sync::Arc::new((#(#kept,)*));
        #call
    }))
}

/// Takes the value a block body ends in as `ty`, as a typed output takes its emits.
fn typed_tail(body: &mut Expr, ty: &Type) {
    if let Expr::Block(block) = body
        && let Some(syn::Stmt::Expr(tail, None)) = block.block.stmts.last_mut()
    {
        *tail = Expr::Verbatim(typed_value(Some(ty), tail));
    }
}

/// Lowers a block body's emits to its outputs, or refuses an `emit` in a body without outputs, a
/// `yield` in one with outputs, and a key on one (spec §3.7).
fn lower_emits(
    body: &mut syn::Block,
    outputs: Option<&[OutputSpec]>,
    yielded: Option<Span>,
    key: Option<&KeyArg>,
) -> syn::Result<()> {
    let mut expr: Expr = Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block: body.clone() });
    lower_emits_expr(&mut expr, outputs, yielded, key)?;
    if let Expr::Block(block) = expr {
        *body = block.block;
    }
    Ok(())
}

/// `lower_emits` for an expression body.
fn lower_emits_expr(
    body: &mut Expr,
    outputs: Option<&[OutputSpec]>,
    yielded: Option<Span>,
    key: Option<&KeyArg>,
) -> syn::Result<()> {
    let Some(outputs) = outputs else {
        let mut scan: NoEmit = NoEmit(None);
        scan.visit_expr(body);
        return scan.0.map_or(Ok(()), Err);
    };
    if let Some(at) = yielded {
        return Err(syn::Error::new(at, "a body with outputs emits; `yield` is for a body without them"));
    }
    if let Some(key) = key {
        return Err(syn::Error::new_spanned(
            key.span_token(),
            "`key` does not apply to a node with outputs or fields yet",
        ));
    }
    let mut lower: LowerEmit<'_> = LowerEmit { outputs, errors: None };
    lower.visit_expr_mut(body);
    lower.errors.map_or(Ok(()), Err)
}

/// Records the identifiers a nested `node!` captures from the enclosing body (spec §4.2).
pub(crate) fn visit_captures(input: &NodeInput, captures: &mut Captures) {
    match (&input.hosted, &input.value) {
        (Some(Hosted::Fields(fields)), _) => {
            // Each field is a nested `node!`, read again as one, that sees the fields before it as a
            // later `let` sees an earlier one, so their names are not captured (spec §3.7).
            captures.push();
            for field in fields {
                if let Ok(nested) = syn::parse2::<NodeInput>(field.form.clone()) {
                    visit_captures(&nested, captures);
                }
                captures.bind(&field.name);
            }
            captures.pop();
        }
        (Some(Hosted::Source(_, block)), _) => captures.expr(&syn::parse_quote!(#block)),
        (_, Expr::Closure(closure)) => {
            // A renamed output is a name the body gives it; its host-node is what it captures.
            let renamed: HashSet<String> =
                input.paths.iter().filter_map(|path: &DepPath| path.rename.as_ref().map(Ident::to_string)).collect();
            for param in &closure.inputs {
                if let Some(ident) = param_ident(param)
                    && !renamed.contains(&ident.to_string())
                {
                    captures.read_ident(ident);
                }
            }
            for path in &input.paths {
                captures.read_ident(&path.base);
            }
            captures.expr(&closure.body);
        }
        (_, other) => captures.expr(other),
    }
    for output in input.hosted.as_ref().and_then(Hosted::outputs).unwrap_or_default() {
        for value in [&output.init, &output.equals].into_iter().flatten() {
            captures.expr(value);
        }
    }
    for option in &input.options {
        let Some(value) = &option.value else { continue };
        match (option.name == "key", value) {
            // A key closure's parameters name variables of the enclosing scope.
            (true, Expr::Closure(closure)) => {
                for param in &closure.inputs {
                    if let Some(ident) = param_ident(param) {
                        captures.read_ident(ident);
                    }
                }
                captures.expr(&closure.body);
            }
            _ => captures.expr(value),
        }
    }
}

/// Adds `error` to those found so far, so every error in the input is reported at once.
fn combine(errors: &mut Option<syn::Error>, error: syn::Error) {
    match errors {
        Some(errors) => errors.combine(error),
        None => *errors = Some(error),
    }
}

/// The identifier of a plain parameter, `name` or `name: Type`.
fn param_ident(pat: &Pat) -> Option<&Ident> {
    match pat {
        Pat::Ident(binding) if binding.by_ref.is_none() && binding.mutability.is_none() && binding.subpat.is_none() => {
            Some(&binding.ident)
        }
        Pat::Type(typed) => param_ident(&typed.pat),
        _ => None,
    }
}

/// The type of a parameter written `name: Type`.
fn param_type(pat: &Pat) -> Option<&Type> {
    match pat {
        Pat::Type(typed) => Some(&typed.ty),
        _ => None,
    }
}

/// Where a body first yields, outside the closures, async blocks and items it holds.
fn first_yield(body: &Expr) -> Option<Span> {
    struct Find(Option<Span>);
    impl<'ast> Visit<'ast> for Find {
        fn visit_expr(&mut self, expr: &'ast Expr) {
            match expr {
                Expr::Yield(found) if self.0.is_none() => self.0 = Some(found.yield_token.span),
                Expr::Closure(_) | Expr::Async(_) => {}
                _ => syn::visit::visit_expr(self, expr),
            }
        }

        fn visit_item(&mut self, _: &'ast syn::Item) {}
    }
    let mut find: Find = Find(None);
    find.visit_expr(body);
    find.0
}
