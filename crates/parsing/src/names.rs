// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Every rule that names what lithia generates: a named type's views, trait, nested types and their module, the
//! module `types!()` defines them in, and the fallback's name ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).

use proc_macro2::Span;
use quote::format_ident;
use syn::Ident;
use syn::ext::IdentExt;

use lithia_ecosystem::ViewKind;

/// The module `types!()` defines its types in, which `pub use self::lithia_types::*;` brings into its own
/// ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
pub const TYPES_MODULE: &str = "lithia_types";

/// The views, in the order a named type's structs are defined.
pub const VIEWS: [ViewKind; 4] = [ViewKind::Own, ViewKind::Accessor, ViewKind::Setter, ViewKind::Dto];

/// The name of a named sub-graph's trait after its type's, `PosFields`
/// ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
pub const TRAIT_SUFFIX: &str = "Fields";

/// The name of the hidden struct a named type's view of handles holds its nodes in, `Pos__lithia_Nodes` after
/// `Pos`, which the view derefs to ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
pub const NODES_SUFFIX: &str = "__lithia_Nodes";

/// The name of the struct of the named type `ty` in `view`: `Pos`, `PosAccessor`, `PosSetter` or `PosDto`.
pub fn view_name(ty: &str, view: ViewKind) -> String {
    format!("{ty}{}", view.suffix())
}

/// The name of the named sub-graph `ty`'s trait, `PosFields`.
pub fn trait_name(ty: &str) -> String {
    format!("{ty}{TRAIT_SUFFIX}")
}

/// The names the types of a site named `ty` take in its module: its type's and its views', and a sub-graph's trait's.
/// `type_names("Pos", true)` is `Pos`, `PosAccessor`, `PosSetter`, `PosDto` and `PosFields` ([spec §4.3]).
///
/// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
pub fn type_names(ty: &str, sub_graph: bool) -> Vec<String> {
    let mut names: Vec<String> = VIEWS.into_iter().map(|view: ViewKind| view_name(ty, view)).collect();
    if sub_graph {
        names.push(trait_name(ty));
    }
    names
}

/// `ident` followed by `suffix`: `Pos` and `Dto` give `PosDto`.
pub fn suffixed(ident: &Ident, suffix: &str) -> Ident {
    match suffix {
        "" => ident.clone(),
        _ => format_ident!("{}{}", ident, suffix),
    }
}

/// A snake_case, SCREAMING_CASE or PascalCase identifier in PascalCase: `make_store` is `MakeStore`.
pub fn pascal(word: &str) -> String {
    let mut pascal: String = String::new();
    for part in word.strip_prefix("r#").unwrap_or(word).split('_') {
        let shouted: bool = !part.chars().any(char::is_lowercase);
        let mut chars: std::str::Chars<'_> = part.chars();
        pascal.extend(chars.next().map(char::to_uppercase).into_iter().flatten());
        if shouted {
            pascal.extend(chars.flat_map(char::to_lowercase));
        } else {
            pascal.push_str(chars.as_str());
        }
    }
    pascal
}

/// The name of a nested sub-graph's type, its field's name in PascalCase: `size` is `Size`; why it
/// has none where that is empty, as for `__`, or `Self`, as for `self_`.
pub fn nested_name(field: &Ident) -> Result<Ident, String> {
    nested_text(&field.unraw().to_string()).map(|name: String| Ident::new(&name, field.span()))
}

/// `nested_name` of a field named `field`, without `r#`, as text.
fn nested_text(field: &str) -> Result<String, String> {
    let name: String = pascal(field);
    match name.as_str() {
        "" | "Self" => Err(crate::diagnostics::no_type_name(field, &name)),
        _ => Ok(name),
    }
}

/// The name of the type nested in the named type `outer` for its field `field`, without `r#`, as its `NAME`
/// shows it: `pos::Size` for `Pos`'s `size`, `pos::size::Inner` for `pos::Size`'s `inner` ([spec §4.3]).
///
/// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
pub fn nested_shown(outer: &str, field: &str) -> Result<String, String> {
    nested_text(field).map(|nested: String| nested_in(outer, &nested))
}

/// The type `nested` of the module of the named type `outer`, as its `NAME` shows it: `nested_in("pos::Size", "Inner")`
/// is `pos::size::Inner`.
pub fn nested_in(outer: &str, nested: &str) -> String {
    match outer.rsplit_once("::") {
        Some((path, last)) => format!("{path}::{}::{nested}", module_name(last)),
        None => format!("{}::{nested}", module_name(outer)),
    }
}

/// The hidden name of a nested type, at the site's module: `__lithia_Pos__Size` for `pos::Size`, and
/// `__lithia_Pos__Size_Inner` for `pos::size::Inner`, which no two chains of names share.
pub fn hidden_name(chain: &[String]) -> Ident {
    format_ident!("__lithia_{}__{}", chain[0], chain[1..].join("_"))
}

/// The identifier of the type a `let` names `name`, given without `r#`: raw where `name` is a keyword, as
/// `let p: r#match = node!(…)` names `r#match` ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
pub fn type_ident(name: &str, span: Span) -> Ident {
    match syn::parse_str::<Ident>(name) {
        Ok(mut ident) => {
            ident.set_span(span);
            ident
        }
        Err(_) => Ident::new_raw(name, span),
    }
}

/// The module that holds a named type's nested types, its name in snake_case: `Pos` is `pos`,
/// `HttpServer` and `HTTPServer` are `http_server`; a keyword is raw, `r#type`.
pub fn module_name(ty: &str) -> Ident {
    let chars: Vec<char> = ty.chars().collect();
    let mut snake: String = String::new();
    for (at, c) in chars.iter().enumerate() {
        if c.is_uppercase() {
            let after_lower: bool = at > 0 && (chars[at - 1].is_lowercase() || chars[at - 1].is_ascii_digit());
            let ends_acronym: bool = at > 0
                && chars[at - 1].is_uppercase()
                && chars.get(at + 1).is_some_and(|next: &char| next.is_lowercase());
            if (after_lower || ends_acronym) && !snake.ends_with('_') {
                snake.push('_');
            }
            snake.extend(c.to_lowercase());
        } else {
            snake.push(*c);
        }
    }
    match syn::parse_str::<Ident>(&snake) {
        Ok(ident) => ident,
        Err(_) if !matches!(snake.as_str(), "crate" | "self" | "super" | "_") => {
            Ident::new_raw(&snake, Span::call_site())
        }
        Err(_) => Ident::new(&format!("{snake}_"), Span::call_site()),
    }
}

/// The name of a call whose site is not found, by its position: `NodeL12C5`
/// ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
pub fn fallback_name(line: usize, column: usize) -> String {
    format!("NodeL{line}C{column}")
}

/// The node path of a call whose site is not found, by its position and with no item: `@L12C5`
/// ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
pub fn fallback_path(line: usize, column: usize) -> String {
    format!("@L{line}C{column}")
}
