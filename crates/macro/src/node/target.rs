// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a call's sub-graph is built as: a struct of its own, or the named type `types!()` defines, which its file
//! must say it may be (spec §4.3, §4.6).

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{Expr, ExprAsync, Ident, Pat, Token};

use lithia_parsing::names::{TYPES_MODULE, type_ident};
use lithia_parsing::syntax::combine;
use lithia_parsing::{
    Declaration, Form, Inferred, Layout, Mismatch, Missing, Named, Naming, NodeInput, Position, Rival, Role, Sub, Taken,
};

use super::options::Resolved;
use super::{Ecosystem, NameOf};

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
    pub(super) fn is_named(&self) -> bool {
        matches!(self, Target::Named { .. })
    }

    /// The name and node path of the call, which its site carries, whatever it is built as (spec §4.3).
    pub(super) fn naming(&self) -> &Naming {
        match self {
            Target::Local(naming, _) | Target::Named { naming, .. } => naming,
        }
    }

    /// Whether the sub-graph is a named type its input makes, once its site's `node!` has checked every field, its
    /// nested sub-graphs' too, by what the file says of each (spec §4.3, §4.6).
    pub(super) fn checked(&self, input: &NodeInput) -> syn::Result<bool> {
        let Some(mut layout) = input.layout().filter(|_: &Layout| self.is_named()) else { return Ok(false) };
        if let Target::Named { fields: Some(fields), .. } = self {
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
pub(super) fn target_of(
    input: &NodeInput,
    resolved: &Resolved,
    name: NameOf,
    ecosystem: Ecosystem,
) -> syn::Result<Target> {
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
pub(super) fn leaf_naming(
    input: &NodeInput,
    form: &Form<'_>,
    resolved: &Resolved,
    name: NameOf,
) -> syn::Result<Naming> {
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
