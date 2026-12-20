// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Which calls are lithia's own macros, `node!` and `types!()`, by the paths spec §4.3 names: read from a
//! macro's path, or from tokens that hold a call.

use proc_macro2::{Spacing, TokenTree};
use syn::Path;

/// Which of lithia's macros a path of `segments` calls, `::` before them if `leading`: `node` or `types`,
/// written bare, as `lithia::node` or as `::lithia::node`; any other path calls neither (spec §4.3).
pub(crate) fn lithia_macro(leading: bool, segments: &[String]) -> Option<&'static str> {
    let name: &str = match segments {
        [name] if !leading => name,
        [krate, name] if krate == "lithia" => name,
        _ => return None,
    };
    ["node", "types"].into_iter().find(|known: &&str| *known == name)
}

/// Which of lithia's macros a macro path calls, as `lithia_macro` reads it.
pub(crate) fn macro_of(path: &Path) -> Option<&'static str> {
    let segments: Vec<String> =
        path.segments.iter().map(|segment: &syn::PathSegment| segment.ident.to_string()).collect();
    lithia_macro(path.leading_colon.is_some(), &segments)
}

/// Whether a macro's path calls lithia's `node!`: `node`, `lithia::node` or `::lithia::node`, and no other path
/// that ends in `node`, as `other::node` (spec §4.3).
pub fn is_node_macro(path: &Path) -> bool {
    macro_of(path) == Some("node")
}

/// The index just past the call of lithia's `node!` whose path starts at `at` in `trees`, its delimited input
/// included: a path `is_node_macro` takes, not the end of a longer one, then `!` and a group (spec §4.3).
pub fn node_call_at(trees: &[TokenTree], at: usize) -> Option<usize> {
    let colons = |i: usize| -> bool {
        matches!(trees.get(i), Some(TokenTree::Punct(p)) if p.as_char() == ':' && p.spacing() == Spacing::Joint)
            && matches!(trees.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == ':')
    };
    let leading: bool = colons(at);
    // A path that goes on from tokens before it, as `node` in `other::node`, is another path.
    let continued: bool = match leading {
        true => at.checked_sub(1).is_some_and(|before: usize| segment_ident(&trees[before])),
        false => at >= 2 && colons(at - 2),
    };
    if continued {
        return None;
    }
    let mut next: usize = if leading { at + 2 } else { at };
    let mut segments: Vec<String> = Vec::new();
    loop {
        let Some(TokenTree::Ident(segment)) = trees.get(next) else { return None };
        segments.push(segment.to_string());
        next += 1;
        if !colons(next) {
            break;
        }
        next += 2;
    }
    let bang: bool = matches!(trees.get(next), Some(TokenTree::Punct(p)) if p.as_char() == '!');
    let group: bool = matches!(trees.get(next + 1), Some(TokenTree::Group(_)));
    (bang && group && lithia_macro(leading, &segments) == Some("node")).then_some(next + 2)
}

/// Whether `tree` can be a path's segment before `::`: an identifier other than a keyword, or `self`, `super`,
/// `crate` or `Self`, so `return ::lithia::node!(…)` starts a path at `::` and `a ::lithia::node!(…)` does not.
fn segment_ident(tree: &TokenTree) -> bool {
    let TokenTree::Ident(ident) = tree else { return false };
    let name: String = ident.to_string();
    matches!(name.as_str(), "self" | "super" | "crate" | "Self")
        || syn::parse2::<syn::Ident>(TokenTree::Ident(ident.clone()).into()).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proc_macro2::TokenStream;

    #[test]
    fn only_the_three_paths_the_spec_names_call_node() {
        let node = |path: &str| -> bool { is_node_macro(&syn::parse_str::<Path>(path).expect("a path")) };
        assert!(node("node") && node("lithia::node") && node("::lithia::node"));
        let others: [&str; 6] = ["other::node", "::node", "crate::node", "lithia::types", "lithia::x::node", "nodes"];
        assert!(others.iter().all(|path: &&str| !node(path)), "{others:?}");
    }

    #[test]
    fn a_call_in_tokens_is_found_by_where_its_path_starts() {
        let trees =
            |text: &str| -> Vec<TokenTree> { text.parse::<TokenStream>().expect("tokens").into_iter().collect() };
        // Each case: the tokens, where to look, and the index past the call, if one of lithia's starts there.
        let cases: &[(&str, usize, Option<usize>)] = &[
            ("node!(1) + 1", 0, Some(3)),
            ("lithia::node!(1)", 0, Some(6)),
            ("::lithia::node!(1)", 0, Some(8)),
            ("return ::lithia::node!(1)", 1, Some(9)),
            ("other::node!(1)", 0, None),
            ("other::node!(1)", 3, None),
            ("lithia::node!(1)", 3, None),
            ("a ::lithia::node!(1)", 1, None),
            ("node!", 0, None),
            ("node (1)", 0, None),
            ("lithia::types!()", 0, None),
        ];
        for (text, at, past) in cases {
            assert_eq!(node_call_at(&trees(text), *at), *past, "{text} at {at}");
        }
    }
}
