// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Where each `node!` call stands in its file, read from its text: the module, item and binding that
//! name its types, and what the names it uses are bound to (spec §3.7, §4.3).

mod bindings;
mod cache;
mod infer;
mod naming;
#[cfg(test)]
mod resolving;
#[cfg(test)]
mod tests;
mod walk;

use std::fmt;

pub use bindings::{Bound, BoundBy, DEPTH, Hop, Init, NodeShape, Resolution, Via};
pub use cache::file_sites;
pub use infer::{Handle, Inferred};
pub use naming::{Mismatch, Named, Naming, built_together, pascal};

/// A position in a file, counted from 1 in lines and in characters, as `proc_macro::Span` counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position {
    /// The line, from 1.
    pub line: usize,
    /// The column in characters, from 1.
    pub column: usize,
}

/// How a site's node is bound, which gives the last part of its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Binding {
    /// `let name = node!(…)`, with its ordinal among the item's bindings of that name, from 1.
    Let {
        /// The bound identifier, without `r#`.
        name: String,
        /// 1 for the item's first binding of the name, 2 for its second, and so on.
        ordinal: usize,
    },
    /// Any other site, with its ordinal among the item's unbound sites, from 1.
    Unbound(usize),
}

/// A `node!` call in a file, and what names it; `name()` gives the name of its types.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    /// Where the call's macro path starts.
    pub position: Position,
    /// The inline modules around the call, outermost first; empty at the file's root.
    pub module: Vec<String>,
    /// The enclosing item's path as written: its `fn`s, an `impl`'s self type and trait, its method.
    pub item: Vec<String>,
    /// How the call's node is bound.
    pub binding: Binding,
    /// The type its `let` names, as `Pos` in `let pos: Pos = node!(…)`.
    pub named: Option<String>,
    /// The `#[cfg(…)]` on each enclosing module, item and `let`, outermost first, as their tokens print.
    pub cfgs: Vec<String>,
    /// The call's tokens inside its delimiters, as their tokens print, for `NodeInput` to parse.
    pub tokens: String,
    /// Whether the call makes a sub-graph, which has a name, a route and, named, a type; a leaf has a type
    /// only where its `let` names one, `let n: Count = node!(0u32)`, an alias of its handle.
    pub sub_graph: bool,
    /// The names its enclosing items bring into scope, which a type defined at module level cannot name.
    pub locals: Vec<Local>,
    /// For a named sub-graph, what each of its fields holds, and for a named leaf, its node, under an empty
    /// path, as the file says at the field or value or where its value is bound (spec §4.3).
    pub inferred: Vec<Inferred>,
}

/// A name an enclosing item brings into a site's scope: a generic parameter, `Self`, or a type
/// declared in the item's body (spec §4.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Local {
    /// The name as written, without `r#`: `T`, `'a`, `N`, `Self` or a type's.
    pub name: String,
    /// How the item brings it in.
    pub kind: LocalKind,
    /// The item, as `fn make`, `impl Wrap<T>` or `trait Shape`.
    pub owner: String,
}

/// How an item brings a name into scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalKind {
    /// A generic parameter: a type's, a lifetime's or a const's.
    Parameter,
    /// `Self`, in an impl or a trait.
    SelfType,
    /// A type the item's body declares.
    Item,
}

/// What else takes a colliding site's name or route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rival {
    /// An earlier named site of the same module, of the same name.
    Site(Position),
    /// An item the module declares, by the position of its name.
    Item(Position),
    /// A name the module imports by name, `use x::Pos;` or `use x::Point as Pos;`, by its position.
    Import(Position),
    /// An earlier site of the same module, of the same route.
    Route(Position),
}

/// A name or route that two places in one module take, which `types!()` reports as an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Collision {
    /// The name both take, or, for `Rival::Route`, the route.
    pub name: String,
    /// The site that takes it.
    pub site: Position,
    /// What takes it too.
    pub rival: Rival,
}

/// Why no call was found: the frontend reports this rather than guess.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotFound {
    /// The file could not be read.
    Unread,
    /// The file does not parse as Rust.
    Unparsed,
    /// No call of the macro sought starts at the position.
    NoCall,
}

impl fmt::Display for NotFound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            NotFound::Unread => "the file could not be read",
            NotFound::Unparsed => "the file does not parse",
            NotFound::NoCall => "no call of the macro starts at the position",
        })
    }
}

impl std::error::Error for NotFound {}

/// A `types!()` call, the inline modules around it, and how many items it stands inside.
#[derive(Debug)]
struct Call {
    position: Position,
    module: Vec<String>,
    depth: usize,
}

/// Where a `types!()` call stands, which decides whether it defines its module's types (spec §4.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Among its module's items, its first call there: it defines the module's types.
    First,
    /// Inside an item: a function's body, an impl, a trait or a `const`.
    InItem,
    /// Among its module's items, after the module's first call, which stands at this position.
    Again(Position),
}

/// A name a module declares in the type namespace: an item, a module or an import.
#[derive(Debug)]
struct Declared {
    module: Vec<String>,
    name: String,
    position: Position,
    cfgs: Vec<String>,
    /// Whether a `use` brings it in by name, rather than an item declaring it.
    import: bool,
}

/// The sites of one file and its `types!()` calls, as owned data.
#[derive(Debug)]
pub struct FileSites {
    sites: Vec<Site>,
    calls: Vec<Call>,
    declared: Vec<Declared>,
    scopes: bindings::Scopes,
}

impl FileSites {
    /// Reads the sites of `source`, the text of a whole file. Spans proc-macro2's fallback made on
    /// this thread before the call are invalid after it, as its lexer's data is released.
    pub fn parse(source: &str) -> Result<FileSites, NotFound> {
        walk::read(source)
    }

    /// Every site of the file, in the order they are written.
    pub fn sites(&self) -> &[Site] {
        &self.sites
    }

    /// What `name`, used at `at`, refers to: the latest `let`, parameter or earlier field of a `node!` before
    /// it, innermost scope first, up to its item (spec §4.3). A use inside another macro's call is not resolved.
    pub fn resolve(&self, name: &str, at: Position) -> Resolution {
        self.scopes.resolve(name, at)
    }

    /// `resolve`, then each binding to another name, as `e` to `d` in `let e = d.clone()`, followed to that
    /// name's binding, `DEPTH` bindings at most; the last hop is where following stops.
    pub fn follow(&self, name: &str, at: Position) -> Vec<Hop> {
        let mut hops: Vec<Hop> = Vec::new();
        let (mut name, mut at): (String, Position) = (name.to_owned(), at);
        while hops.len() < DEPTH {
            let resolution: Resolution = self.resolve(&name, at);
            let next: Option<(String, Position)> = match &resolution {
                Resolution::Bound(Bound { init: Init::Name { name, at, .. }, .. }) => Some((name.clone(), *at)),
                _ => None,
            };
            hops.push(Hop { name, at, resolution });
            let Some(next) = next else { break };
            (name, at) = next;
        }
        hops
    }

    /// The site whose `node!` path starts at `line` and `column`.
    pub fn locate(&self, line: usize, column: usize) -> Result<Site, NotFound> {
        let at: Position = Position { line, column };
        self.sites.iter().find(|site: &&Site| site.position == at).cloned().ok_or(NotFound::NoCall)
    }

    /// The sites in the module of the `types!()` call at `line` and `column`, not those of modules inside it.
    pub fn module_sites(&self, line: usize, column: usize) -> Result<Vec<Site>, NotFound> {
        let module: &[String] = self.module_at(line, column)?;
        Ok(self.sites.iter().filter(|site: &&Site| site.module == module).cloned().collect())
    }

    /// The names and routes taken twice in the module of the `types!()` call at `line` and `column`;
    /// a call that makes a sub-graph takes a route, and one its `let` names a name.
    pub fn collisions(&self, line: usize, column: usize) -> Result<Vec<Collision>, NotFound> {
        let module: &[String] = self.module_at(line, column)?;
        Ok(naming::collisions(&self.typed(module), &self.declared_in(module)))
    }

    /// The named sites of the module of the `types!()` call at `line` and `column` that it defines a
    /// type for: each sub-graph or leaf its `let` names that collides with nothing before it, in order.
    pub fn named_sites(&self, line: usize, column: usize) -> Result<Vec<Site>, NotFound> {
        let module: &[String] = self.module_at(line, column)?;
        let typed: Vec<Site> = self.typed(module);
        let taken: Vec<Position> = naming::collisions(&typed, &self.declared_in(module))
            .iter()
            .map(|collision: &Collision| collision.site)
            .collect();
        let free = |site: &&Site| -> bool { site.named.is_some() && !taken.contains(&site.position) };
        Ok(typed.iter().filter(free).cloned().collect())
    }

    /// Where the `types!()` call at `line` and `column` stands: first among its module's items, inside
    /// an item, or after the module's first call.
    pub fn placement(&self, line: usize, column: usize) -> Result<Placement, NotFound> {
        let at: Position = Position { line, column };
        let call: &Call = self.calls.iter().find(|call: &&Call| call.position == at).ok_or(NotFound::NoCall)?;
        if call.depth > 0 {
            return Ok(Placement::InItem);
        }
        let first: Option<&Call> =
            self.calls.iter().find(|other: &&Call| other.module == call.module && other.depth == 0);
        Ok(match first {
            Some(first) if first.position != at => Placement::Again(first.position),
            _ => Placement::First,
        })
    }

    /// Where the module of the `types!()` call at `line` and `column` declares `name` in the type
    /// namespace, built together with `cfgs`, if it does.
    pub fn declared(
        &self,
        line: usize,
        column: usize,
        name: &str,
        cfgs: &[String],
    ) -> Result<Option<Position>, NotFound> {
        let module: &[String] = self.module_at(line, column)?;
        let found: Option<&Declared> = self.declared.iter().find(|declared: &&Declared| {
            declared.module == module && declared.name == name && naming::built_together(&declared.cfgs, cfgs)
        });
        Ok(found.map(|declared: &Declared| declared.position))
    }

    /// Whether `module` calls `types!()` among its items, which defines the types its named sites take.
    pub fn declares_types(&self, module: &[String]) -> bool {
        self.calls.iter().any(|call: &Call| call.module == module && call.depth == 0)
    }

    /// What `site` collides with, as `collisions` reports it: an item or import of its module or an
    /// earlier named site of its name, or an earlier site of its route.
    pub fn taken(&self, site: &Site) -> Option<Rival> {
        let collisions: Vec<Collision> = naming::collisions(&self.typed(&site.module), &self.declared_in(&site.module));
        collisions.into_iter().find(|collision: &Collision| collision.site == site.position).map(|c: Collision| c.rival)
    }

    /// The sites of `module` that take a route or a name: each sub-graph, and each leaf its `let` names.
    fn typed(&self, module: &[String]) -> Vec<Site> {
        let typed = |site: &&Site| -> bool { site.module == module && (site.sub_graph || site.named.is_some()) };
        self.sites.iter().filter(typed).cloned().collect()
    }

    /// The names `module` declares in the type namespace.
    fn declared_in(&self, module: &[String]) -> Vec<&Declared> {
        self.declared.iter().filter(|declared: &&Declared| declared.module == module).collect()
    }

    /// The module of the `types!()` call at `line` and `column`.
    fn module_at(&self, line: usize, column: usize) -> Result<&[String], NotFound> {
        let at: Position = Position { line, column };
        let call: Option<&Call> = self.calls.iter().find(|call: &&Call| call.position == at);
        call.map(|call: &Call| call.module.as_slice()).ok_or(NotFound::NoCall)
    }
}

/// The site whose `node!` path starts at `line` and `column` of `source`.
pub fn locate(source: &str, line: usize, column: usize) -> Result<Site, NotFound> {
    FileSites::parse(source)?.locate(line, column)
}

/// The sites in the module of the `types!()` call at `line` and `column` of `source`.
pub fn module_sites(source: &str, line: usize, column: usize) -> Result<Vec<Site>, NotFound> {
    FileSites::parse(source)?.module_sites(line, column)
}

/// The names taken twice in the module of the `types!()` call at `line` and `column` of `source`.
pub fn collisions(source: &str, line: usize, column: usize) -> Result<Vec<Collision>, NotFound> {
    FileSites::parse(source)?.collisions(line, column)
}
