// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Where each `node!` call stands in its file, read from its text: the module, item and binding that
//! name its types, and what the names it uses are bound to ([spec §3.7], [§4.3]).
//!
//! [spec §3.7]: https://lilybw.com/lithia/spec/#37-outputs-and-fields
//! [§4.3]: https://lilybw.com/lithia/spec/#43-site

mod alike;
mod bindings;
mod cache;
mod doctest;
mod include;
mod infer;
mod naming;
#[cfg(test)]
mod tests;
mod walk;

use std::collections::HashMap;
use std::fmt;

pub use bindings::{
    BindingInit, BindingRoute, BindingStep, Bound, BoundBy, BoundNodeForm, MAX_FOLLOW_DEPTH, Resolution, looked_at,
};
pub use cache::{bytes_read, file_sites};
pub use doctest::{SoughtCall, sites_of};
pub use include::{Includer, generated, included, includer};
pub use infer::{Inferred, InferredHandle};
use naming::LET;
pub use naming::{
    Declaration, Mismatch, MissingTypesCause, NamedTypeInfo, Naming, TakenName, built_together, field_call,
};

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
pub enum SiteBinding {
    /// `let name = node!(…)`, with its ordinal among the item's bindings of that name, from 1.
    Let {
        /// The bound identifier, without `r#`.
        name: String,
        /// 1 for the item's first binding of the name, 2 for its second, and so on.
        ordinal: usize,
    },
    /// The value its function returns, `fn make() -> Pos { node!(…) }`, its type named by the function's return
    /// type, its node path `make@return`; it takes no ordinal ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
    Returned,
    /// A field's whole form in a `node!` of fields, `x: node!(5u32)`: its outer's name with its field's in
    /// PascalCase and its outer's node path with its field's, `MakeRectX` and `make@rect.x` ([spec §4.3]).
    ///
    /// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
    Field {
        /// Its name: `MakeRectX`, or a named type's nested type's, `pos::Size`.
        name: String,
        /// Its node path below its module, `make@rect.x`.
        path: String,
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
    /// The enclosing item's path in Rust's syntax, as its node path writes it: `Shop`, `cart`, or for a trait's
    /// impl `<Shop as From<u32>>`, `from` ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
    pub item_path: Vec<String>,
    /// How the call's node is bound.
    pub binding: SiteBinding,
    /// The type its `let` names, as `Pos` in `let pos: Pos = node!(…)`, or its function's return type, as in
    /// `fn make() -> Pos { node!(…) }`.
    pub named: Option<String>,
    /// The `#[cfg(…)]` on each enclosing module, item and `let`, outermost first, as their tokens print.
    pub cfgs: Vec<String>,
    /// The call's tokens inside its delimiters, as their tokens print, for `NodeInput` to parse.
    pub tokens: String,
    /// Whether the call makes a sub-graph, whose node path no other of its module's may take and which, named, has a
    /// type; a leaf has a type only where its `let` names one, `let n: Count = node!(0u32)`, an alias of its handle.
    pub sub_graph: bool,
    /// The names its enclosing items bring into scope, which a type defined at module level cannot name.
    pub locals: Vec<Local>,
    /// For a named sub-graph, what each of its fields holds, and for a named leaf, its node, under an empty
    /// path, as the file says at the field or value or where its value is bound ([spec §4.3]).
    ///
    /// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
    pub inferred: Vec<Inferred>,
    /// The earlier site whose `let` this one's is, as the branches of `let p: Pos = if c { node!(…) } else { … }`, or
    /// whose function's value it is too: it shares that site's name, node path and type ([spec §4.3]).
    ///
    /// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
    pub shared: Option<Position>,
}

/// A name an enclosing item brings into a site's scope: a generic parameter, `Self`, or a type
/// declared in the item's body ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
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
    /// A name a `use` in the item's body brings in.
    Import,
}

/// What else takes a colliding site's name or node path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollidingSite {
    /// An earlier named site of the same module, of the same name.
    Site(Position),
    /// An item the module declares, by the position of its name.
    Item(Position),
    /// A name the module imports by name, `use x::Pos;` or `use x::Point as Pos;`, by its position.
    Import(Position),
    /// An earlier site of the same module, of the same node path.
    Path(Position),
}

/// A name or node path that two places in one module take, which `types!()` reports as an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Collision {
    /// The name both take, or, for `CollidingSite::Path`, the node path.
    pub name: String,
    /// The site that takes it.
    pub site: Position,
    /// What takes it too.
    pub rival: CollidingSite,
}

/// Why no call was found: the frontend reports this rather than guess.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotFound {
    /// The file could not be read.
    Unread,
    /// The file does not parse as Rust, as syn reads it: syn's reason, and where in the file it stands
    /// ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
    Unparsed {
        /// What syn says, as `expected `;``.
        message: String,
        /// Where syn's error starts.
        at: Position,
    },
    /// No call of the macro sought starts at the position.
    NoCall,
}

impl fmt::Display for NotFound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotFound::Unread => f.write_str("the file could not be read"),
            NotFound::Unparsed { message, at } => {
                write!(f, "the file does not parse at {}: {message}", crate::diagnostics::place("", *at))
            }
            NotFound::NoCall => f.write_str("no call of the macro starts at the position"),
        }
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

/// Where a `types!()` call stands, which decides whether it defines its module's types
/// ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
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
    /// What declares it: an alias, another item, or a `use` that brings it in by name.
    declaration: Declaration,
}

/// A `node!` call a `macro_rules!` body writes under a `let` that names a type, which no `types!()` can read.
#[derive(Clone, Debug, PartialEq, Eq)]
struct InMacro {
    /// Where the call's path starts.
    position: Position,
    /// The type as written, `Pos` or `$name`.
    named: String,
    /// The macro's name.
    macro_name: String,
}

/// The sites of one file and its `types!()` calls, as owned data.
#[derive(Debug)]
pub struct FileSites {
    /// The file as messages show it, `src/lib.rs`; empty for a source read without one.
    file: String,
    sites: Vec<Site>,
    /// Each site's index in `sites`, by where its call starts.
    by_position: HashMap<Position, usize>,
    calls: Vec<Call>,
    declared: Vec<Declared>,
    scopes: bindings::Scopes,
    includes: Vec<include::Include>,
    in_macros: Vec<InMacro>,
    /// Each inline module's path, outermost first.
    modules: Vec<Vec<String>>,
    /// The collisions of each module that has sites, found once.
    collided: HashMap<Vec<String>, Vec<Collision>>,
}

impl FileSites {
    /// Reads the sites of `source`, the text of a whole file. Spans proc-macro2's fallback made on
    /// this thread before the call are invalid after it, as its lexer's data is released.
    pub fn parse(source: &str) -> Result<FileSites, NotFound> {
        walk::read(source, "")
    }

    /// `parse` of the text of `file`, as messages show it, which places in its messages name
    /// ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
    pub fn parse_file(source: &str, file: &str) -> Result<FileSites, NotFound> {
        walk::read(source, file)
    }

    /// The file as messages show it, `src/lib.rs`; empty for a source read without one.
    pub fn file(&self) -> &str {
        &self.file
    }

    /// A place in the file, as messages show it: `file:line:column`
    /// ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
    pub fn place(&self, at: Position) -> String {
        crate::diagnostics::place(&self.file, at)
    }

    /// Every site of the file, in the order they are written.
    pub fn sites(&self) -> &[Site] {
        &self.sites
    }

    /// What `name`, used at `at`, refers to: the latest `let`, parameter or earlier field of a `node!` before
    /// it, innermost scope first, up to its item ([spec §4.3]). A use inside another macro's call is not resolved.
    ///
    /// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
    pub fn resolve(&self, name: &str, at: Position) -> Resolution {
        self.scopes.resolve(name, at)
    }

    /// `resolve`, then each binding to another name, as `e` to `d` in `let e = d.clone()`, followed to that
    /// name's binding, `MAX_FOLLOW_DEPTH` bindings at most; the last hop is where following stops.
    pub fn follow(&self, name: &str, at: Position) -> Vec<BindingStep> {
        let mut hops: Vec<BindingStep> = Vec::new();
        let (mut name, mut at): (String, Position) = (name.to_owned(), at);
        while hops.len() < MAX_FOLLOW_DEPTH {
            let resolution: Resolution = self.resolve(&name, at);
            let next: Option<(String, Position)> = match &resolution {
                Resolution::Bound(Bound { init: BindingInit::Name { name, at, .. }, .. }) => Some((name.clone(), *at)),
                _ => None,
            };
            hops.push(BindingStep { name, at, resolution });
            let Some(next) = next else { break };
            (name, at) = next;
        }
        hops
    }

    /// The site whose `node!` path starts at `line` and `column`.
    pub fn locate(&self, line: usize, column: usize) -> Result<Site, NotFound> {
        self.site_at(Position { line, column }).cloned().ok_or(NotFound::NoCall)
    }

    /// The site whose call starts at `at`, found by its position in one step however many sites the file has.
    fn site_at(&self, at: Position) -> Option<&Site> {
        self.by_position.get(&at).map(|index: &usize| &self.sites[*index])
    }

    /// The sites in the module of the `types!()` call at `line` and `column`, not those of modules inside it.
    pub fn module_sites(&self, line: usize, column: usize) -> Result<Vec<Site>, NotFound> {
        let module: &[String] = self.module_at(line, column)?;
        Ok(self.sites.iter().filter(|site: &&Site| site.module == module).cloned().collect())
    }

    /// The names and node paths taken twice in the module of the `types!()` call at `line` and `column`;
    /// a call that makes a sub-graph takes a node path, and one its `let` names a name.
    pub fn collisions(&self, line: usize, column: usize) -> Result<Vec<Collision>, NotFound> {
        let module: &[String] = self.module_at(line, column)?;
        Ok(self.module_collisions(module).to_vec())
    }

    /// The named sites of the module of the `types!()` call at `line` and `column` that it defines a
    /// type for: each sub-graph or leaf its `let` names that collides with nothing before it, in order.
    pub fn named_sites(&self, line: usize, column: usize) -> Result<Vec<Site>, NotFound> {
        let module: &[String] = self.module_at(line, column)?;
        Ok(self.module_named(module))
    }

    /// The named sites of `module` that its `types!()` defines a type for, as `named_sites` finds them; a site
    /// that shares its `let` with an earlier one takes that one's type.
    pub fn module_named(&self, module: &[String]) -> Vec<Site> {
        let collisions: &[Collision] = self.module_collisions(module);
        let free = |site: &&Site| -> bool {
            site.module == module
                && site.named.is_some()
                && site.shared.is_none()
                && !collisions.iter().any(|collision: &Collision| collision.site == site.position)
        };
        self.sites.iter().filter(free).cloned().collect()
    }

    /// The collisions of `module`, found once when the file is read.
    pub fn module_collisions(&self, module: &[String]) -> &[Collision] {
        self.collided.get(module).map_or(&[], Vec::as_slice)
    }

    /// The collisions of every module of the file that has sites.
    fn all_collisions(&self) -> HashMap<Vec<String>, Vec<Collision>> {
        let mut modules: Vec<&Vec<String>> = self.sites.iter().map(|site: &Site| &site.module).collect();
        modules.sort();
        modules.dedup();
        modules
            .into_iter()
            .map(|module: &Vec<String>| {
                (module.clone(), naming::collisions(&self.typed(module), &self.declared_in(module)))
            })
            .collect()
    }

    /// Where the named `let` the site `site` shares with an earlier site makes another type than that one's: the
    /// first difference, naming both sites; `None` where they agree or `site` shares no `let` ([spec §4.3]).
    ///
    /// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
    pub fn differs(&self, site: &Site) -> Option<String> {
        let head: &Site = self.site_at(site.shared?)?;
        alike::difference(&self.file, head, site)
    }

    /// The type a `macro_rules!` body names at `line` and `column`, where it writes a `node!` under a `let` that
    /// names one, and the macro's name.
    pub fn in_macro(&self, line: usize, column: usize) -> Option<(String, String)> {
        let at: Position = Position { line, column };
        self.in_macros
            .iter()
            .find(|found: &&InMacro| found.position == at)
            .map(|found: &InMacro| (found.named.clone(), found.macro_name.clone()))
    }

    /// Whether `module` is an inline module of the file, or its root.
    pub fn has_module(&self, module: &[String]) -> bool {
        module.is_empty() || self.modules.iter().any(|known: &Vec<String>| known == module)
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

    /// The module of the `types!()` call at `line` and `column`, outermost first.
    pub fn call_module(&self, line: usize, column: usize) -> Result<Vec<String>, NotFound> {
        self.module_at(line, column).map(<[String]>::to_vec)
    }

    /// Whether `module` calls `types!()` among its items, which defines the types its named sites take.
    pub fn declares_types(&self, module: &[String]) -> bool {
        self.calls.iter().any(|call: &Call| call.module == module && call.depth == 0)
    }

    /// What `site` collides with, as `collisions` reports it: an item, import or earlier named site that takes one of
    /// its types, or an earlier site of its node path; for a site that shares its `let`, what the earlier one does.
    pub fn taken(&self, site: &Site) -> Option<TakenName> {
        let position: Position = site.shared.unwrap_or(site.position);
        let collision: Collision = self
            .module_collisions(&site.module)
            .iter()
            .find(|collision: &&Collision| collision.site == position)
            .cloned()?;
        let rival: Option<&Site> = match collision.rival {
            CollidingSite::Site(earlier) => self.site_at(earlier),
            _ => None,
        };
        let by: Option<String> = rival.and_then(|rival: &Site| rival.named.clone());
        let namer: &'static str = rival.map_or(LET, Site::namer);
        let declaration: Option<Declaration> = match collision.rival {
            CollidingSite::Item(at) | CollidingSite::Import(at) => self
                .declared
                .iter()
                .find(|declared: &&Declared| declared.module == site.module && declared.position == at)
                .map(|declared: &Declared| declared.declaration.clone()),
            _ => None,
        };
        Some(TakenName { name: collision.name, rival: collision.rival, by, namer, declaration })
    }

    /// The type the `let` of the site at `at` names, if a site stands there and its `let` names one.
    pub fn named_at(&self, at: Position) -> Option<&str> {
        self.site_at(at).and_then(|site: &Site| site.named.as_deref())
    }

    /// What the item or import whose name stands at `at` declares, if one of the file's does.
    pub fn declaration_at(&self, at: Position) -> Option<Declaration> {
        let found: Option<&Declared> = self.declared.iter().find(|declared: &&Declared| declared.position == at);
        found.map(|declared: &Declared| declared.declaration.clone())
    }

    /// What names the type of the site at `at`, as `Site::namer` says it: "`let`" where no site stands there.
    pub fn namer_at(&self, at: Position) -> &'static str {
        self.site_at(at).map_or(LET, Site::namer)
    }

    /// The sites of `module` that take a node path or a name: each sub-graph, and each named leaf; a site that shares
    /// its `let` with an earlier one, and a field's `node!`, part of its outer's, take nothing of their own.
    fn typed(&self, module: &[String]) -> Vec<&Site> {
        let typed = |site: &&Site| -> bool {
            site.module == module
                && site.shared.is_none()
                && !matches!(site.binding, SiteBinding::Field { .. })
                && (site.sub_graph || site.named.is_some())
        };
        self.sites.iter().filter(typed).collect()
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
