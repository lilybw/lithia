// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Where a node was created, and the name and node path of that place (spec §4.3).

use std::fmt;
use std::hash::{Hash, Hasher};

/// A site's identity within one build: the address of its static `Site`.
pub(crate) type SiteAddress = usize;

/// Where a node was created, recorded at compile time for diagnostics.
/// `eprintln!("{}:{} in {}", site.file, site.line, site.function());`
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct Site {
    /// Source file of the `node!` call.
    pub file: &'static str,
    /// Line of the `node!` call.
    pub line: u32,
    /// Column of the `node!` call.
    pub column: u32,
    /// Module path of the `node!` call.
    pub module: &'static str,
    /// Resolves the path of the enclosing function, which `function()` gives.
    pub(crate) function: fn() -> &'static str,
    /// The start of the macro input, stringified; empty in builds without debug assertions.
    pub tokens: &'static str,
    /// The call's stable name, from where it stands in its file: `MakeStoreTodos` for `let todos` in `fn make_store`.
    pub name: &'static str,
    /// The node path, lithia's variant of a URL for nodes, as `SubGraphType::PATH` gives it:
    /// `app::store::make_store@todos`.
    pub path: &'static str,
    /// Nodes from this site that support holds, for the pile-up warning (spec §12).
    pub(crate) support_held_count: &'static dyn SupportHeldCount,
}

/// Reaches a site's count. A `Site` holds it as `dyn`, so a map keyed by sites shows clippy no atomic
/// inside its key, which `mutable_key_type` would flag though equality and hashing never read it.
pub(crate) trait SupportHeldCount: Sync {
    #[allow(clippy::disallowed_types)]
    fn count(&self) -> &std::sync::atomic::AtomicUsize;
}

impl SupportHeldCount for SupportHeldCounter {
    #[allow(clippy::disallowed_types)]
    fn count(&self) -> &std::sync::atomic::AtomicUsize {
        &self.0
    }
}

/// A count kept per site, beside its `Site`, so counting takes no shared lock.
#[doc(hidden)]
pub struct SupportHeldCounter(
    // A diagnostic count, never synchronising anything, so loom need not see it.
    #[allow(clippy::disallowed_types)] pub(crate) std::sync::atomic::AtomicUsize,
);

impl SupportHeldCounter {
    #[allow(clippy::disallowed_types)]
    pub const fn new() -> SupportHeldCounter {
        SupportHeldCounter(std::sync::atomic::AtomicUsize::new(0))
    }
}

impl Default for SupportHeldCounter {
    fn default() -> SupportHeldCounter {
        SupportHeldCounter::new()
    }
}

impl Site {
    /// Builds a site; only `node!` does, so a field can be added without breaking callers.
    #[doc(hidden)]
    #[allow(clippy::too_many_arguments)]
    pub const fn __new(
        file: &'static str,
        line: u32,
        column: u32,
        module: &'static str,
        function: fn() -> &'static str,
        tokens: &'static str,
        name: &'static str,
        path: &'static str,
        support_held_count: &'static SupportHeldCounter,
    ) -> Site {
        Site { file, line, column, module, function, tokens, name, path, support_held_count }
    }

    /// The site of an output of the node this one makes, by its own name and path; only `node!` does (spec §4.3).
    #[doc(hidden)]
    pub const fn __of_output(&self, name: &'static str, path: &'static str) -> Site {
        Site { name, path, ..*self }
    }
}

impl Site {
    /// Path of the function the `node!` call stands in, resolved on first call.
    /// `assert!(count.node.site().function().ends_with("make_store"));`
    pub fn function(&self) -> &'static str {
        (self.function)()
    }

    /// Whether the node path is the fallback's, `app::shop@L3C9`, which holds only while nothing above the call moves:
    /// its site could not be read from its file, and code keying state by node paths may refuse it ([spec §4.3]).
    ///
    /// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
    pub fn is_positional(&self) -> bool {
        // A path read from the file has an item between its module and `@`; the fallback's has none, and its site,
        // up to a field's `.`, is `L` and `C` with the line and the column.
        let Some(site) = self.path.strip_prefix(self.module).and_then(|rest: &str| rest.strip_prefix("@L")) else {
            return false;
        };
        let site: &str = site.split('.').next().unwrap_or(site);
        let digits = |text: &str| -> bool { !text.is_empty() && text.bytes().all(|byte: u8| byte.is_ascii_digit()) };
        site.split_once('C').is_some_and(|(line, column): (&str, &str)| digits(line) && digits(column))
    }
}

impl fmt::Debug for Site {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Site")
            .field("file", &self.file)
            .field("line", &self.line)
            .field("column", &self.column)
            .field("module", &self.module)
            .field("function", &self.function())
            .field("tokens", &self.tokens)
            .field("name", &self.name)
            .field("path", &self.path)
            .finish()
    }
}

/// Two sites are equal where their calls are: the same file, line, column, name and node path ([spec §3.4]).
/// `let mut runs: HashMap<Site, u32> = HashMap::new(); *runs.entry(failure.site).or_default() += 1;`
///
/// [spec §3.4]: https://lilybw.com/lithia/spec/#34-state-and-error
impl PartialEq for Site {
    fn eq(&self, other: &Site) -> bool {
        (self.file, self.line, self.column, self.name, self.path)
            == (other.file, other.line, other.column, other.name, other.path)
    }
}

impl Eq for Site {}

/// Hashes the fields equality compares.
impl Hash for Site {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (self.file, self.line, self.column, self.name, self.path).hash(state);
    }
}

impl fmt::Display for Site {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{} in {}", self.file, self.line, self.column, self.function())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one() -> &'static str {
        "one"
    }

    fn two() -> &'static str {
        "two"
    }

    static FIRST: SupportHeldCounter = SupportHeldCounter::new();
    static SECOND: SupportHeldCounter = SupportHeldCounter::new();

    fn site(file: &'static str, at: (u32, u32), name: &'static str, path: &'static str) -> Site {
        Site::__new(file, at.0, at.1, "app", one, "", name, path, &FIRST)
    }

    #[test]
    fn sites_are_equal_where_their_calls_are_whatever_their_function_and_count() {
        use std::hash::BuildHasher;
        let here: Site = site("src/a.rs", (3, 5), "RunCount", "app::run@count");
        let again: Site = Site { function: two, tokens: "0", module: "other", support_held_count: &SECOND, ..here };
        let state: std::collections::hash_map::RandomState = std::collections::hash_map::RandomState::new();
        assert!(here == again && state.hash_one(here) == state.hash_one(again));
        let others: [Site; 5] = [
            site("src/b.rs", (3, 5), "RunCount", "app::run@count"),
            site("src/a.rs", (4, 5), "RunCount", "app::run@count"),
            site("src/a.rs", (3, 6), "RunCount", "app::run@count"),
            site("src/a.rs", (3, 5), "RunTotal", "app::run@count"),
            site("src/a.rs", (3, 5), "RunCount", "app::run@total"),
        ];
        assert!(others.iter().all(|other: &Site| *other != here && state.hash_one(*other) != state.hash_one(here)));
    }

    #[test]
    fn only_the_fallbacks_node_path_is_positional() {
        let path =
            |path: &'static str| -> Site { Site::__new("src/a.rs", 3, 9, "app::shop", one, "", "", path, &FIRST) };
        let positional: [&'static str; 2] = ["app::shop@L3C9", "app::shop@L3C9.size.w"];
        assert!(positional.iter().all(|at: &&'static str| path(at).is_positional()), "{positional:?}");
        // A binding may be spelled like the fallback's site, below an item; and a site outside every item has an
        // ordinal for its binding.
        let read: [&'static str; 6] = [
            "app::shop::make@L3C9",
            "app::shop::make@pos",
            "app::shop@1",
            "app::shop@LC9",
            "app::shop@L3C",
            "other@L3C9",
        ];
        assert!(read.iter().all(|at: &&'static str| !path(at).is_positional()), "{read:?}");
    }
}
