// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Renaming a body's `self` to `__self`, the clone it captures, in its code and in the macros it calls (spec §4.2).

use proc_macro2::{Ident, TokenStream, TokenTree};
use syn::Macro;
use syn::visit_mut::VisitMut;

use lithia_parsing::macros::{KnownMacro, known};

use super::punct;

/// Renames a body's `self` to `__self`, the clone it captures; nested items keep their own `self`,
/// and `self::` paths are left alone.
pub(crate) struct RewriteSelf;

impl VisitMut for RewriteSelf {
    fn visit_expr_path_mut(&mut self, node: &mut syn::ExprPath) {
        let path: &mut syn::Path = &mut node.path;
        if node.qself.is_none() && path.leading_colon.is_none() && path.segments.len() == 1 {
            let segment: &mut syn::PathSegment = &mut path.segments[0];
            if segment.ident == "self" && segment.arguments.is_none() {
                segment.ident = Ident::new("__self", segment.ident.span());
            }
        }
    }

    fn visit_item_mut(&mut self, _: &mut syn::Item) {}

    fn visit_macro_mut(&mut self, node: &mut Macro) {
        // A formatting macro's format string, or a tracing macro's message, may name `self` inline.
        let format: Option<Option<usize>> = match known(&node.path) {
            Some(KnownMacro { formats_at: Some(at), .. }) => Some(Some(*at)),
            Some(KnownMacro { tracing: true, .. }) => Some(None),
            _ => None,
        };
        node.tokens = rename_self_tokens(std::mem::take(&mut node.tokens), format);
    }
}

/// A macro's tokens with `self` renamed as plain tokens, since they need not parse; `format` names the
/// argument holding the format string, or, as `Some(None)`, the first lone string literal.
fn rename_self_tokens(tokens: TokenStream, format: Option<Option<usize>>) -> TokenStream {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut out: Vec<TokenTree> = Vec::with_capacity(trees.len());
    let mut argument: usize = 0;
    let mut renamed_format: bool = false;
    for (index, tree) in trees.iter().enumerate() {
        match tree {
            TokenTree::Ident(ident) if ident == "self" => {
                let path_follows: bool = matches!(
                    (trees.get(index + 1), trees.get(index + 2)),
                    (Some(TokenTree::Punct(a)), Some(TokenTree::Punct(b))) if a.as_char() == ':' && b.as_char() == ':'
                );
                out.push(if path_follows {
                    tree.clone()
                } else {
                    TokenTree::Ident(Ident::new("__self", ident.span()))
                });
            }
            TokenTree::Group(group) => {
                let mut rebuilt: proc_macro2::Group =
                    proc_macro2::Group::new(group.delimiter(), rename_self_tokens(group.stream(), None));
                rebuilt.set_span(group.span());
                out.push(TokenTree::Group(rebuilt));
            }
            TokenTree::Literal(literal) if !renamed_format => {
                let alone: bool = (index == 0 || punct(&trees[index - 1]) == Some(','))
                    && trees.get(index + 1).is_none_or(|next: &TokenTree| punct(next) == Some(','));
                let at_format: bool = match format {
                    Some(Some(at)) => argument == at && alone,
                    Some(None) => alone && syn::parse2::<syn::LitStr>(tree.clone().into()).is_ok(),
                    None => false,
                };
                renamed_format |= at_format;
                let renamed: Option<proc_macro2::Literal> = at_format
                    .then(|| rename_inline_self(&literal.to_string()))
                    .flatten()
                    .and_then(|text: String| text.parse::<proc_macro2::Literal>().ok());
                out.push(match renamed {
                    Some(mut renamed) => {
                        renamed.set_span(literal.span());
                        TokenTree::Literal(renamed)
                    }
                    None => tree.clone(),
                });
            }
            other => out.push(other.clone()),
        }
        if punct(tree) == Some(',') {
            argument += 1;
        }
    }
    out.into_iter().collect()
}

/// A string literal's source with each inline `{self}` or `{self:…}` argument renamed `__self`.
fn rename_inline_self(text: &str) -> Option<String> {
    let mut out: String = String::with_capacity(text.len() + 8);
    let mut changed: bool = false;
    let mut rest: &str = text;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if rest.starts_with("{{") {
            out.push_str("{{");
            rest = &rest[2..];
        } else if rest.starts_with("{self") && matches!(rest.as_bytes().get(5), Some(b'}' | b':')) {
            out.push_str("{__self");
            rest = &rest[5..];
            changed = true;
        } else {
            out.push('{');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    changed.then_some(out)
}

#[cfg(test)]
mod tests {
    use quote::ToTokens;
    use syn::Expr;
    use syn::visit_mut::VisitMut;

    use super::RewriteSelf;

    fn rewritten(src: &str) -> String {
        let mut expr: Expr = syn::parse_str(src).expect("parses");
        RewriteSelf.visit_expr_mut(&mut expr);
        expr.to_token_stream().to_string()
    }

    #[test]
    fn rewriting_self_leaves_nested_items_and_self_paths_alone() {
        let out: String = rewritten(
            r#"{ use std::fmt::{self}; impl T { fn f(&self) {} } let a = self.a; self::g(); format!("{self:?} {{self}}") }"#,
        );
        assert!(out.contains("use std :: fmt :: { self }"), "{out}");
        assert!(out.contains("fn f (& self)"), "{out}");
        assert!(out.contains("let a = __self . a"), "{out}");
        assert!(out.contains("self :: g ()"), "{out}");
        assert!(out.contains(r#""{__self:?} {{self}}""#), "{out}");
    }

    #[test]
    fn rewriting_self_renames_only_the_format_string() {
        let out: String = rewritten(r#"assert_eq!(self.a, "{self}", "{self}")"#);
        assert!(out.contains(r#"__self . a , "{self}" , "{__self}""#), "{out}");
    }
}
