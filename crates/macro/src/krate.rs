// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The path expansions name lithia by: the crate being compiled reaches lithia-core by its dependency's name,
//! `::reactive` where it renames it, or through a facade that re-exports it, `::lita::lithia` (spec §4.3).

use std::cell::RefCell;

use proc_macro2::{Ident, Punct, Spacing, Span, TokenStream, TokenTree};

thread_local! {
    /// The segments of the path this thread's expansions name lithia by, `["lithia"]` until a call reads the crate's
    /// manifest. Tokens live only as long as the call that made them, so the path is kept as text.
    static SEGMENTS: RefCell<Vec<String>> = RefCell::new(vec!["lithia".to_owned()]);
}

/// Reads how the crate being compiled reaches lithia-core, from its `Cargo.toml`, for the call this thread
/// expands now; the analyses then take a call of `node!` by that name as lithia's too.
pub(crate) fn enter() {
    let found: lithia_ecosystem::LithiaPath = lithia_ecosystem::compiled_lithia();
    lithia_parsing::macros::set_lithia_names(found.names());
    let segments: Vec<String> =
        found.path().split("::").filter(|segment: &&str| !segment.is_empty()).map(str::to_owned).collect();
    SEGMENTS.with(|current: &RefCell<Vec<String>>| *current.borrow_mut() = segments);
}

/// The path expansions name lithia by, `::lithia`.
pub(crate) fn lithia() -> TokenStream {
    lithia_at(Span::call_site())
}

/// `lithia()`, each token at `span`, as `quote_spanned!` spans the tokens it writes.
pub(crate) fn lithia_at(span: Span) -> TokenStream {
    let colons = |span: Span| -> [TokenTree; 2] {
        let mut first: Punct = Punct::new(':', Spacing::Joint);
        let mut second: Punct = Punct::new(':', Spacing::Alone);
        first.set_span(span);
        second.set_span(span);
        [TokenTree::Punct(first), TokenTree::Punct(second)]
    };
    SEGMENTS.with(|current: &RefCell<Vec<String>>| {
        current
            .borrow()
            .iter()
            .flat_map(|segment: &String| {
                let [first, second]: [TokenTree; 2] = colons(span);
                [first, second, TokenTree::Ident(Ident::new(segment, span))]
            })
            .collect()
    })
}

/// `lithia()` as written in a string, `"::lithia"`, for an attribute that takes a path as a literal.
pub(crate) fn lithia_text() -> String {
    SEGMENTS.with(|current: &RefCell<Vec<String>>| {
        current.borrow().iter().map(|segment: &String| format!("::{segment}")).collect()
    })
}
