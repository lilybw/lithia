// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The names a pattern and a `use` bind, which the capture analysis and the walk over a file both follow
//! ([spec §4.2](https://lilybw.com/lithia/spec/#42-automatic-capture), [§4.3](https://lilybw.com/lithia/spec/#43-site)).

use syn::visit::{self, Visit};
use syn::{Expr, ExprConst, Ident, ItemUse, Pat, PatIdent, UseTree};

/// Every name a pattern binds, `a` and `b` in `(a, Some(b))`, not looking into the expressions in it.
pub fn pattern_names(pat: &Pat) -> Vec<Ident> {
    /// Collects the identifiers of a pattern.
    struct Names(Vec<Ident>);
    impl<'ast> Visit<'ast> for Names {
        fn visit_pat_ident(&mut self, pat: &'ast PatIdent) {
            self.0.push(pat.ident.clone());
            visit::visit_pat_ident(self, pat);
        }

        fn visit_expr(&mut self, _: &'ast Expr) {}

        // An inline `const` pattern's block is visited as itself, not as an expression; its `let`s are its own.
        fn visit_expr_const(&mut self, _: &'ast ExprConst) {}
    }
    let mut names: Names = Names(Vec::new());
    names.visit_pat(pat);
    names.0
}

/// Every name a `use` brings in, with what it imports as written: `Spot` with `other::Point as Spot`; `self` in a
/// group is the name before it, and `_` and `*` bring in none.
pub fn imported_names(import: &ItemUse) -> Vec<(&Ident, String)> {
    let mut names: Vec<(&Ident, String)> = Vec::new();
    let root: &str = if import.leading_colon.is_some() { "::" } else { "" };
    imported_below(&import.tree, root, None, &mut names);
    names
}

/// `imported_names` of the part `tree` below `prefix`, whose last name is `parent`.
fn imported_below<'a>(
    tree: &'a UseTree,
    prefix: &str,
    parent: Option<&'a Ident>,
    names: &mut Vec<(&'a Ident, String)>,
) {
    match tree {
        UseTree::Path(path) => {
            imported_below(&path.tree, &format!("{prefix}{}::", path.ident), Some(&path.ident), names);
        }
        UseTree::Name(name) if name.ident == "self" => {
            names.extend(parent.map(|parent: &Ident| (parent, prefix.trim_end_matches("::").to_owned())));
        }
        UseTree::Name(name) => names.push((&name.ident, format!("{prefix}{}", name.ident))),
        UseTree::Rename(rename) if rename.rename != "_" => {
            names.push((&rename.rename, format!("{prefix}{} as {}", rename.ident, rename.rename)));
        }
        UseTree::Group(group) => {
            group.items.iter().for_each(|tree: &UseTree| imported_below(tree, prefix, parent, names));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use syn::Pat;
    use syn::parse::Parser;

    use super::pattern_names;

    #[test]
    fn a_const_blocks_own_names_are_not_the_patterns() {
        // Stable rustc has no such pattern, so only the names are checked.
        let pat: Pat = Pat::parse_single.parse_str("(a, const { let limit = 3; limit })").expect("a pattern");
        let names: Vec<String> = pattern_names(&pat).iter().map(ToString::to_string).collect();
        assert_eq!(names, ["a"]);
    }
}
