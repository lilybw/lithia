// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a call's sub-graph is built as: a struct of its own, or the named type `types!()` defines, which its file
//! must say it may be (spec §4.3, §4.6).

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{Expr, ExprAsync, Ident, Pat, Token};

use lithia_parsing::diagnostics::{self, MessageSource};
use lithia_parsing::input::{Form, NodeInput};
use lithia_parsing::layout::{Layout, Role, SubNodeSpec};
use lithia_parsing::names::{TYPES_MODULE, type_ident};
use lithia_parsing::site::{CollidingSite, Inferred, Mismatch, NamedTypeInfo, Naming, Position, TakenName};
use lithia_parsing::syntax::combine;

use super::options::ResolvedOptions;
use super::{EcosystemAttributesFn, NameOf};

/// What a call's sub-graph is built as (spec §4.3).
pub(crate) enum SubGraphTarget {
    /// A struct local to the call, implementing `SubGraphType` with this naming and carrying these attributes, the
    /// ecosystem's; a leaf's naming, with none, builds no struct.
    Local(Naming, TokenStream),
    /// The named type `types!()` defines, by its path from the call's module; `unit` where its
    /// host-node holds `()` as no own type is written.
    Named {
        /// The type's path from the call's module.
        path: syn::Path,
        /// Whether its host-node holds `()` for want of a type written, `|ins| -> T`.
        unit: bool,
        /// What its file says each field holds (spec §4.3); `None` for a nested sub-graph, whose outer `node!`
        /// checks its fields.
        fields: Option<Vec<Inferred>>,
        /// Its name and node path, which its site carries.
        naming: Naming,
    },
}

impl SubGraphTarget {
    /// Whether the sub-graph is built as a named type.
    pub(super) fn is_named(&self) -> bool {
        matches!(self, SubGraphTarget::Named { .. })
    }

    /// The name and node path of the call, which its site carries, whatever it is built as (spec §4.3).
    pub(super) fn naming(&self) -> &Naming {
        match self {
            SubGraphTarget::Local(naming, _) | SubGraphTarget::Named { naming, .. } => naming,
        }
    }

    /// Whether the sub-graph is a named type its input makes, once its site's `node!` has checked every field, its
    /// nested sub-graphs' too, by what the file says of each (spec §4.3, §4.6).
    pub(super) fn checked(&self, input: &NodeInput) -> syn::Result<bool> {
        let Some(mut layout) = input.layout().filter(|_: &Layout| self.is_named()) else { return Ok(false) };
        if let SubGraphTarget::Named { fields: Some(fields), .. } = self {
            layout.infer(fields);
            let mut errors: Option<syn::Error> = None;
            untyped(&layout, &mut errors);
            if let Some(errors) = errors {
                return Err(errors);
            }
        }
        Ok(true)
    }

    /// Whether the sub-graph is named and its host-node holds `()`, which its body's value must be.
    pub(super) fn unit_host(&self) -> bool {
        matches!(self, SubGraphTarget::Named { unit: true, .. })
    }
}

/// Why `node!` refuses a named site, from what its file says: no `types!()`, or what takes its name or node path
/// before it (spec §4.3, §4.6); `what` is "sub-graph" or "node".
fn refusal(named: &NamedTypeInfo, path: &str, what: &str) -> Option<String> {
    let NamedTypeInfo { name, file, declared, taken, differs, namer, handle, .. }: &NamedTypeInfo = named;
    // The module's own alias or import of the name says what it is and how to mend it (spec §4.6).
    if let Some(message) = diagnostics::declared_here(named, MessageSource::Node) {
        return Some(message);
    }
    if !declared {
        // A leaf's handle may be written in place of the name, where `types!()` is missing.
        let or_handle: String = handle.as_ref().map_or_else(String::new, |handle: &String| {
            format!(", or write the handle in place of `{name}`, as {}", named.in_place(handle))
        });
        return Some(diagnostics::no_types(named, what, &or_handle));
    }
    let Some(taken) = taken else { return differs.clone() };
    let at = |p: Position| -> String { diagnostics::place(file, p) };
    let TakenName { name: taken_name, rival, by, namer: rival_namer, declaration }: &TakenName = taken;
    Some(match rival {
        CollidingSite::Item(p) => diagnostics::generated_beside(
            MessageSource::Node,
            taken_name,
            namer,
            name,
            "declares",
            declaration.as_ref(),
            &at(*p),
        ),
        CollidingSite::Import(p) => diagnostics::generated_beside(
            MessageSource::Node,
            taken_name,
            namer,
            name,
            "imports",
            declaration.as_ref(),
            &at(*p),
        ),
        CollidingSite::Site(p) if taken_name == name && by.as_deref() == Some(taken_name.as_str()) => {
            diagnostics::named_twice(MessageSource::Node, name, &at(*p))
        }
        CollidingSite::Site(p) => diagnostics::generated_twice(
            MessageSource::Node,
            taken_name,
            namer,
            name,
            &at(*p),
            rival_namer,
            by.as_deref().unwrap_or(taken_name),
        ),
        CollidingSite::Path(p) => diagnostics::path_twice(MessageSource::Node, path, &at(*p)),
    })
}

/// What the sub-graph of `input` is built as: the type its `__lithia_type` option or its site names, else a struct of
/// its own, named by its `__lithia_name` option or its site, which `name` reads from its file, carrying `ecosystem`'s (spec §4.3).
pub(super) fn target_of(
    input: &NodeInput,
    resolved: &ResolvedOptions,
    name: NameOf,
    ecosystem: EcosystemAttributesFn,
) -> syn::Result<SubGraphTarget> {
    let unit: bool = input.ty.is_none();
    let at: Span = Span::call_site();
    let read = || -> syn::Result<Naming> {
        name(&input.tokens, false).map_err(|why: Mismatch| syn::Error::new(at, diagnostics::mismatch(why, "sub-graph")))
    };
    if let Some(path) = &resolved.named {
        // Its outer `node!` gives its name and node path with its type.
        let naming: Naming = match &resolved.naming {
            Some(naming) => naming.clone(),
            None => read()?,
        };
        return Ok(SubGraphTarget::Named { path: path.clone(), unit, fields: None, naming });
    }
    if let Some(naming) = &resolved.naming {
        return Ok(SubGraphTarget::Local(naming.clone(), ecosystem()));
    }
    let naming: Naming = read()?;
    let Some(named) = &naming.named else { return Ok(SubGraphTarget::Local(naming, ecosystem())) };
    if let Some(message) = refusal(named, &naming.path, "sub-graph") {
        return Err(syn::Error::new(at, message));
    }
    // The type is built by its path in the hidden module, which no import of the module can make ambiguous.
    let module: Ident = Ident::new(TYPES_MODULE, at);
    let ident: Ident = type_ident(&named.name, at);
    let fields: Option<Vec<Inferred>> = Some(named.fields.clone());
    Ok(SubGraphTarget::Named { path: syn::parse_quote!(self::#module::#ident), unit, fields, naming })
}

/// A leaf's name and node path: those its outer `node!` gives a field's node, else its site's, read from its file; a
/// leaf its `let` names, `let b: Bar = node!(5u32)`, is checked by what its file says (spec §4.3, §4.6).
pub(super) fn leaf_naming(
    input: &NodeInput,
    form: &Form<'_>,
    resolved: &ResolvedOptions,
    name: NameOf,
) -> syn::Result<Naming> {
    if let Some(naming) = &resolved.naming {
        return Ok(naming.clone());
    }
    let naming: Naming = match name(&input.tokens, true) {
        Ok(naming) => naming,
        Err(why) => return Err(syn::Error::new(Span::call_site(), diagnostics::mismatch(why, "node"))),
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
pub(super) fn unit_tail(stmts: &mut [syn::Stmt]) {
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
    let check: TokenStream = {
        let lithia: TokenStream = crate::krate::lithia_at(at);
        quote_spanned!(at=> #lithia::__private::unit_host)
    };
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
        let SubNodeSpec { name, ty, role, error, .. }: &SubNodeSpec = sub;
        let message: String = match error {
            Some(error) => error.clone(),
            None if ty.is_some() || matches!(role, Role::Graph(_) | Role::Named(_)) => continue,
            None if layout.fields => format!("a named sub-graph's fields spell their types: `{name}: Type = …`"),
            None => format!("a named sub-graph's outputs spell their types: `{name}: Type`"),
        };
        combine(errors, syn::Error::new_spanned(name, message));
    }
}
