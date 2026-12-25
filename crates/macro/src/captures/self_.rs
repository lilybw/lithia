// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Renaming a body's `self` to `__self`, the clone it captures, in its code and in the macros it calls (spec §4.2).

use proc_macro2::{Ident, TokenStream, TokenTree};
use syn::Macro;
use syn::visit_mut::VisitMut;

use lithia_parsing::syntax::{regrouped, single_name};

use super::{ArgumentReading, CaptureAnalyzer, punct};

/// Renames a body's `self` to `__self`, the clone it captures; nested items keep their own `self`,
/// and `self::` paths are left alone.
pub(crate) struct RewriteSelf;

impl VisitMut for RewriteSelf {
    fn visit_expr_path_mut(&mut self, node: &mut syn::ExprPath) {
        if single_name(node).is_some_and(|name: &Ident| name == "self") {
            let name: &mut Ident = &mut node.path.segments[0].ident;
            *name = Ident::new("__self", name.span());
        }
    }

    fn visit_item_mut(&mut self, _: &mut syn::Item) {}

    fn visit_macro_mut(&mut self, node: &mut Macro) {
        // The string renamed is the one the captures are read from, so the analysis says how it reads the macro.
        let reading: ArgumentReading = CaptureAnalyzer::new().mac_arguments(node);
        node.tokens = rename_self_tokens(std::mem::take(&mut node.tokens), reading);
    }
}

/// The macro call whose input is the group at `at` in `trees`, `path!(…)`; `None` for any other group, as the one
/// after the `!` that negates in `return !(…)`.
fn call_around_group(trees: &[TokenTree], at: usize) -> Option<Macro> {
    let mut start: usize = at.checked_sub(2).filter(|_: &usize| punct(&trees[at - 1]) == Some('!'))?;
    // Back over the path: each `::`, and the segment before it where one stands there.
    while start >= 2 && punct(&trees[start - 2]) == Some(':') && punct(&trees[start - 1]) == Some(':') {
        let segment: bool = start >= 3 && syn::parse2::<Ident>(trees[start - 3].clone().into()).is_ok();
        start -= if segment { 3 } else { 2 };
        if !segment {
            break;
        }
    }
    syn::parse2(trees[start..=at].iter().cloned().collect()).ok()
}

/// A macro's tokens with `self` renamed as plain tokens, since they need not parse, and in the format string the
/// analysis reads in them, those of the macros they call included (spec §4.2).
fn rename_self_tokens(tokens: TokenStream, reading: ArgumentReading) -> TokenStream {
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
                let inside: ArgumentReading = match (reading, call_around_group(&trees, index)) {
                    (ArgumentReading::Tokens, _) => ArgumentReading::Tokens,
                    (_, Some(call)) => CaptureAnalyzer::new().mac_arguments(&call),
                    (_, None) => ArgumentReading::Code,
                };
                out.push(TokenTree::Group(regrouped(group, rename_self_tokens(group.stream(), inside))));
            }
            TokenTree::Literal(literal) if !renamed_format => {
                let alone: bool = (index == 0 || punct(&trees[index - 1]) == Some(','))
                    && trees.get(index + 1).is_none_or(|next: &TokenTree| punct(next) == Some(','));
                let at_format: bool = match reading {
                    ArgumentReading::CodeFormattingAt(at) => argument == at && alone,
                    ArgumentReading::CodeFormattingFirstString => {
                        alone && syn::parse2::<syn::LitStr>(tree.clone().into()).is_ok()
                    }
                    ArgumentReading::Tokens | ArgumentReading::Code => false,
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
    fn rewriting_self_renames_each_string_the_captures_are_read_from() {
        // A macro lithia does not know has its first string literal scanned, and so does a transparent one; a macro
        // called in another's arguments is read as well.
        let out: String = rewritten(r#"my_log!(level, "{self}", "{self}")"#);
        assert!(out.contains(r#"level , "{__self}" , "{self}""#), "{out}");
        let out: String =
            rewritten(r#"(dbg!("{self}"), vec![format!("{self}")], println!("{}", format!("{self:?}")))"#);
        assert!(out.contains(r#"dbg ! ("{__self}")"#) && out.contains(r#"format ! ("{__self}")"#), "{out}");
        assert!(out.contains(r#"println ! ("{}" , format ! ("{__self:?}"))"#), "{out}");
        let out: String = rewritten(r#"{ m!(log!("{self}"); warn!("{self}"); other::node!("{self}")); }"#);
        assert_eq!(out.matches("{__self}").count(), 3, "{out}");
        // Not scanned: a pattern, lithia's `node!`'s value, and all in arguments no parser reads.
        for source in [
            r#"matches!(x, "{self}")"#,
            r#"m!(lithia::node!("{self}"))"#,
            r#"m!(::lithia::node!("{self}"))"#,
            r#"m!(level => "{self}")"#,
            r#"html!(<p> format!("{self}") </p>)"#,
        ] {
            let out: String = rewritten(source);
            assert!(out.contains("{self}") && !out.contains("__self"), "{out}");
        }
    }

    #[test]
    fn rewriting_self_renames_only_the_format_string() {
        let out: String = rewritten(r#"assert_eq!(self.a, "{self}", "{self}")"#);
        assert!(out.contains(r#"__self . a , "{self}" , "{__self}""#), "{out}");
    }
}
