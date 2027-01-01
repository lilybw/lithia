// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Helpers on syn's trees that both macros share: gathering errors, spelling tokens as source writes them,
//! unwrapping groups and parentheses, the names code binds, and the scans for what leaves a body, a `yield` in it
//! and where it awaits.

use proc_macro2::{Delimiter, Group, Spacing, TokenStream, TokenTree};
use syn::parse::ParseStream;
use syn::punctuated::Punctuated;
use syn::{Expr, ExprPath, Ident, PathSegment, Token};

pub mod awaits;
pub mod bound_names;
pub mod exits;
pub mod yields;

pub use awaits::{await_in_own_code, awaits};
pub use bound_names::{imported_names, pattern_names};
pub use exits::{ExitScan, leaves, never_completes, visit_as_code};
pub use yields::{OwnExpressions, refuse_yield};

/// Adds `error` to those found so far, so every error is reported at once.
pub fn combine(errors: &mut Option<syn::Error>, error: syn::Error) {
    match errors {
        Some(errors) => errors.combine(error),
        None => *errors = Some(error),
    }
}

/// An expression without the invisible groups a `macro_rules!` fragment arrives in, however many there are.
pub fn ungroup_all(expr: &Expr) -> &Expr {
    match expr {
        Expr::Group(group) => ungroup_all(&group.expr),
        other => other,
    }
}

/// An expression without its invisible groups and one pair of parentheses, which a value in parentheses keeps.
pub fn unparen_one(expr: &Expr) -> &Expr {
    match ungroup_all(expr) {
        Expr::Paren(paren) => &paren.expr,
        _ => expr,
    }
}

/// An expression without every pair of parentheses and invisible group around it.
pub fn unparen_all(expr: &Expr) -> &Expr {
    match ungroup_all(expr) {
        Expr::Paren(paren) => unparen_all(&paren.expr),
        other => other,
    }
}

/// Whether the input goes on with `name:`, as a field and a labelled group do, and not with `name::`.
pub fn named_ahead(input: ParseStream<'_>) -> bool {
    input.peek(Ident) && input.peek2(Token![:]) && !input.peek2(Token![::])
}

/// `group` holding `tokens` instead, in its delimiters and at its span.
pub fn regrouped(group: &Group, tokens: TokenStream) -> Group {
    let mut regrouped: Group = Group::new(group.delimiter(), tokens);
    regrouped.set_span(group.span());
    regrouped
}

/// The one name a path is, without generics: `count`, and neither `row::count` nor `count::<u8>`.
pub fn single_name(path: &ExprPath) -> Option<&Ident> {
    let segments: &Punctuated<PathSegment, Token![::]> = &path.path.segments;
    let plain: bool = path.qself.is_none() && path.path.leading_colon.is_none() && segments.len() == 1;
    (plain && segments[0].arguments.is_none()).then(|| &segments[0].ident)
}

/// The statements of a body: a block's own, or the expression alone.
pub fn body_stmts(body: &Expr) -> Vec<syn::Stmt> {
    match body {
        Expr::Block(block) if block.attrs.is_empty() && block.label.is_none() => block.block.stmts.clone(),
        other => vec![syn::Stmt::Expr(other.clone(), None)],
    }
}

/// Tokens as source spells them: no space inside a path, a type's angle brackets or a call, one after a comma, a
/// semicolon or a colon, and around a binary operator. `spell(quote!(Vec < u8 >))` is `Vec<u8>`.
pub fn spell(tokens: TokenStream) -> String {
    let mut text: String = String::new();
    // Whether the last token ends an operand, so an operator after it is binary; the punctuation read so far.
    let mut word: bool = false;
    // Whether the last token is a keyword, which a bracket after it does not index: `&mut [u8]`.
    let mut keyword: bool = false;
    let mut punct: String = String::new();
    for tree in tokens {
        if let TokenTree::Punct(next) = &tree {
            punct.push(next.as_char());
            if next.spacing() == Spacing::Joint && next.as_char() != '\'' {
                continue;
            }
        }
        if !punct.is_empty() {
            match punct.as_str() {
                "::" | "." | "#" | "'" | "<" | "!" => text += &punct,
                ">" | ">>" | "?" => {
                    text += &punct;
                    punct.clear();
                    word = true;
                    continue;
                }
                "," | ";" | ":" => text += &format!("{punct} "),
                _ if word => text += &format!(" {punct} "),
                _ => text += &punct,
            }
            punct.clear();
            word = false;
        }
        match &tree {
            TokenTree::Punct(_) => {}
            TokenTree::Ident(ident) => {
                if word {
                    text.push(' ');
                }
                text += &tree.to_string();
                word = true;
                keyword = syn::parse2::<syn::Ident>(TokenTree::Ident(ident.clone()).into()).is_err();
                continue;
            }
            TokenTree::Literal(_) => {
                if word {
                    text.push(' ');
                }
                text += &tree.to_string();
                word = true;
            }
            TokenTree::Group(group) => {
                let inner: String = spell(group.stream());
                let (open, close): (&str, &str) = match group.delimiter() {
                    Delimiter::Parenthesis => ("(", ")"),
                    Delimiter::Bracket => (if keyword { " [" } else { "[" }, "]"),
                    Delimiter::Brace if inner.is_empty() => (if word { " {" } else { "{" }, "}"),
                    Delimiter::Brace => (if word { " { " } else { "{ " }, " }"),
                    Delimiter::None => ("", ""),
                };
                text += &format!("{open}{inner}{close}");
                word = true;
            }
        }
        keyword = false;
    }
    text += &punct;
    text.trim_end().to_owned()
}

/// Whether tokens are only paths, literals, fields, calls, indexes, macros and prefixes `-` and `&`, which a message
/// may spell in full.
pub fn plain(tokens: TokenStream) -> bool {
    let mut word: bool = false;
    for tree in tokens {
        let next: bool = match &tree {
            TokenTree::Ident(_) | TokenTree::Literal(_) if !word => true,
            TokenTree::Punct(punct) if matches!(punct.as_char(), ':' | '.') => false,
            TokenTree::Punct(punct)
                if (punct.as_char() == '!') == word && matches!(punct.as_char(), '!' | '-' | '&') =>
            {
                false
            }
            TokenTree::Punct(punct) if punct.as_char() == ',' => false,
            TokenTree::Group(group) if group.delimiter() != Delimiter::Brace => {
                if !plain(group.stream()) {
                    return false;
                }
                true
            }
            _ => return false,
        };
        word = next;
    }
    true
}

#[cfg(test)]
mod tests {
    use proc_macro2::TokenStream;
    use quote::ToTokens;
    use syn::Expr;

    use super::{plain, spell, unparen_all, unparen_one};

    /// Tokens, and how a message spells them.
    const SPELLED: &[(&str, &str)] = &[
        ("Vec < u8 >", "Vec<u8>"),
        ("Option < Vec < u8 > >", "Option<Vec<u8>>"),
        ("& 'static str", "&'static str"),
        ("& 'a mut [Vec < u8 > ; 4]", "&'a mut [Vec<u8>; 4]"),
        ("(A , B ,)", "(A, B,)"),
        ("dyn Fn (u32) -> bool + Send", "dyn Fn(u32) -> bool + Send"),
        ("< Shop as From < u32 > > :: from", "<Shop as From<u32>>::from"),
        ("lithia :: DerivedHandle < u32 >", "lithia::DerivedHandle<u32>"),
        ("flavor = \"current_thread\" , start_paused = true", "flavor = \"current_thread\", start_paused = true"),
        ("a == - b", "a == -b"),
        ("vec ! [1 , 2]", "vec![1, 2]"),
        ("rows [- 1] . id", "rows[-1].id"),
        ("make () ? . id", "make()?.id"),
        ("Point { x : 1 }", "Point { x: 1 }"),
        ("Unit { }", "Unit {}"),
    ];

    #[test]
    fn tokens_are_spelled_as_source_writes_them() {
        let failed: Vec<String> = SPELLED
            .iter()
            .filter_map(|(tokens, expected): &(&str, &str)| {
                let got: String = spell(tokens.parse::<TokenStream>().expect("the tokens lex"));
                (got != *expected).then(|| format!("`{tokens}`: got `{got}`, expected `{expected}`"))
            })
            .collect();
        assert!(failed.is_empty(), "spell is wrong for:\n{}", failed.join("\n"));
    }

    #[test]
    fn only_paths_literals_fields_calls_and_macros_are_plain() {
        let is_plain = |text: &str| -> bool { plain(text.parse::<TokenStream>().expect("the tokens lex")) };
        assert!(
            ["a::b", "-1", "&x", "x.y(1, 2)", "vec![1]", "\"text\"", "f(g(h))"]
                .iter()
                .all(|text: &&str| is_plain(text))
        );
        assert!(!["a + b", "|x| x", "S { a }", "a b", "x as u8"].iter().any(|text: &&str| is_plain(text)));
    }

    #[test]
    fn one_pair_of_parentheses_or_all_of_them_come_off() {
        let expr: Expr = syn::parse_str("((x))").expect("parses");
        assert_eq!(unparen_one(&expr).to_token_stream().to_string(), "(x)");
        assert_eq!(unparen_all(&expr).to_token_stream().to_string(), "x");
    }
}
