// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Renaming a body's `self` to `__self`, the clone it captures, in its code and in the macros it calls (spec §4.2).

use std::ops::Range;

use proc_macro2::{Ident, TokenStream, TokenTree};
use quote::ToTokens;
use syn::parse::Parser;
use syn::visit_mut::{self, VisitMut};
use syn::{Block, Macro, Pat, Stmt};

use lithia_parsing::macros::segment_ident;
use lithia_parsing::syntax::{regrouped, single_name};

use super::{ArgumentReading, CaptureAnalyzer, inline_names, punct};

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

    // A pattern's or a type's macro is not read for captures, so nothing in it is renamed.
    fn visit_pat_mut(&mut self, node: &mut Pat) {
        if !matches!(node, Pat::Macro(_)) {
            visit_mut::visit_pat_mut(self, node);
        }
    }

    fn visit_type_macro_mut(&mut self, _: &mut syn::TypeMacro) {}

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
        let segment: bool = start >= 3 && segment_ident(&trees[start - 3]);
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
    // An item among statements keeps its own `self`: the analysis skips it, as the visit of a body does.
    if !matches!(reading, ArgumentReading::Tokens)
        && let Ok(stmts) = Block::parse_within.parse2(tokens.clone())
        && stmts.iter().any(|stmt: &Stmt| matches!(stmt, Stmt::Item(_)))
    {
        let renamed = |stmt: Stmt| -> TokenStream {
            match stmt {
                Stmt::Item(item) => item.into_token_stream(),
                other => rename_self_tokens(other.into_token_stream(), reading),
            }
        };
        return stmts.into_iter().map(renamed).collect();
    }
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut out: Vec<TokenTree> = Vec::with_capacity(trees.len());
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
                    (_, None) => ArgumentReading::Code { format_string_at: None },
                };
                out.push(TokenTree::Group(regrouped(group, rename_self_tokens(group.stream(), inside))));
            }
            TokenTree::Literal(literal) if matches!(reading, ArgumentReading::Code { format_string_at: Some(at) } if at == index) =>
            {
                let renamed: Option<proc_macro2::Literal> = rename_inline_self(&literal.to_string())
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
    }
    out.into_iter().collect()
}

/// A string literal's source with each inline name that is `self`, as the captures read names, renamed `__self`.
fn rename_inline_self(text: &str) -> Option<String> {
    let found: Vec<Range<usize>> =
        inline_names(text).into_iter().filter(|at: &Range<usize>| &text[at.clone()] == "self").collect();
    let mut out: String = text.to_owned();
    // From the last, so each range before it still holds.
    found.iter().rev().for_each(|at: &Range<usize>| out.replace_range(at.clone(), "__self"));
    (!found.is_empty()).then_some(out)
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
        // A macro lithia does not know has its first string literal scanned; a macro called in another's arguments is
        // read as well.
        let out: String = rewritten(r#"my_log!(level, "{self}", "{self}")"#);
        assert!(out.contains(r#"level , "{__self}" , "{self}""#), "{out}");
        let out: String =
            rewritten(r#"(dbg!("{self}"), vec![format!("{self}")], println!("{}", format!("{self:?}")))"#);
        assert!(out.contains(r#"dbg ! ("{self}")"#) && out.contains(r#"format ! ("{__self}")"#), "{out}");
        assert!(out.contains(r#"println ! ("{}" , format ! ("{__self:?}"))"#), "{out}");
        let out: String = rewritten(r#"{ m!(log!("{self}"); warn!("{self}"); other::node!("{self}")); }"#);
        assert_eq!(out.matches("{__self}").count(), 3, "{out}");
        // Not scanned: a known macro that formats nothing, a pattern, lithia's `node!`'s value, and all in arguments no
        // parser reads.
        for source in [
            r#"vec!["{self}"]"#,
            r#"concat!("{self}", "!")"#,
            r#"stringify!("{self}")"#,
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
    fn rewriting_self_renames_the_format_string_past_a_turbofishs_comma() {
        // The comma between `_, _` ends no argument.
        let out: String = rewritten(r#"assert!(it.collect::<HashMap<_, _>>().is_empty(), "{self}")"#);
        assert!(out.contains(r#"is_empty () , "{__self}""#), "{out}");
        let out: String = rewritten(r#"assert_eq!(f::<A, B>(), "{self}", "{self}")"#);
        assert!(out.contains(r#"() , "{self}" , "{__self}""#), "{out}");
        let out: String = rewritten(r#"my_log!(f::<A, B>(), "{self}")"#);
        assert!(out.contains(r#"() , "{__self}""#), "{out}");
    }

    #[test]
    fn rewriting_self_renames_every_inline_name_the_captures_read() {
        // A width or precision, a space before the colon or the brace, and the `0` flag before a width.
        let out: String = rewritten(r#"format!("{:>self$} {:.self$} {self } {self :?} {:0self$} {{self}}", a, b, c)"#);
        assert!(out.contains(r#""{:>__self$} {:.__self$} {__self } {__self :?} {:0__self$} {{self}}""#), "{out}");
    }

    #[test]
    fn rewriting_self_reads_a_macros_whole_path() {
        // Another `node!`, whose string is scanned, though its path ends as lithia's does.
        let paths: [&str; 3] = ["crate::lithia::node", "super::lithia::node", "self::lithia::node"];
        for path in paths {
            let out: String = rewritten(&format!(r#"m!({path}!("{{self}}"))"#));
            assert!(out.contains("{__self}"), "{out}");
        }
    }

    #[test]
    fn rewriting_self_goes_only_where_the_captures_do() {
        // A pattern's or a type's macro is not read for captures.
        let out: String = rewritten(r#"match v { pat!(self, "{self}") => { let x: ty!(self) = 0; x } }"#);
        assert!(!out.contains("__self"), "{out}");
        // An item in a macro's arguments keeps its own `self`, its formatting included.
        let out: String = rewritten(r#"m!(impl T { fn f(&self) { print!("{self}") } })"#);
        assert!(!out.contains("__self"), "{out}");
        let out: String = rewritten(r#"m!(let a = self.a; fn f(&self) -> u8 { self.n } a + self.b)"#);
        assert!(out.contains("fn f (& self) -> u8 { self . n }"), "{out}");
        assert_eq!(out.matches("__self").count(), 2, "{out}");
        // In a block at any depth, a nested `node!`'s body included.
        let out: String =
            rewritten(r#"(lithia::node!(|x| { impl T { fn f(&self) {} } self.a }), m!(x, { fn g(&self) {} self.b }))"#);
        assert!(out.contains("fn f (& self)") && out.contains("fn g (& self)"), "{out}");
        assert_eq!(out.matches("__self").count(), 2, "{out}");
    }

    #[test]
    fn rewriting_self_renames_only_the_format_string() {
        let out: String = rewritten(r#"assert_eq!(self.a, "{self}", "{self}")"#);
        assert!(out.contains(r#"__self . a , "{self}" , "{__self}""#), "{out}");
    }
}
