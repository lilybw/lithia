// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Where each `node!` call stands in its file, read from the file's text: the module, item and
//! binding that name the sub-graph types generated for it (spec §3.7, §4.3).

mod cache;
mod naming;
#[cfg(test)]
mod tests;
mod walk;

use std::fmt;

pub use cache::file_sites;
pub(crate) use naming::pascal;
pub use naming::{Named, Naming};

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
    /// Whether the call makes a sub-graph, which has a name and a type; a leaf has neither, and its
    /// annotation, as in `let n: Count = node!(0)`, names a type declared elsewhere.
    pub sub_graph: bool,
}

/// What else takes a colliding site's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rival {
    /// An earlier site in the same module.
    Site(Position),
    /// An item the module declares, by the position of its name.
    Item(Position),
}

/// A name that two places in one module take, which `types!()` reports as an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Collision {
    /// The name both take.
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

/// A `types!()` call, and the inline modules around it.
#[derive(Debug)]
struct Call {
    position: Position,
    module: Vec<String>,
}

/// A name a module declares in the type namespace: an item, a module or an import.
#[derive(Debug)]
struct Declared {
    module: Vec<String>,
    name: String,
    position: Position,
    cfgs: Vec<String>,
}

/// The sites of one file and its `types!()` calls, as owned data.
#[derive(Debug)]
pub struct FileSites {
    sites: Vec<Site>,
    calls: Vec<Call>,
    declared: Vec<Declared>,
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

    /// The names taken twice in the module of the `types!()` call at `line` and `column`; only a call
    /// that makes a sub-graph takes a name.
    pub fn collisions(&self, line: usize, column: usize) -> Result<Vec<Collision>, NotFound> {
        let module: &[String] = self.module_at(line, column)?;
        Ok(naming::collisions(&self.graphs(module), &self.declared_in(module)))
    }

    /// The named sites of the module of the `types!()` call at `line` and `column` that it defines a
    /// type for: each that makes a sub-graph and whose name nothing before it takes, in order.
    pub fn named_sites(&self, line: usize, column: usize) -> Result<Vec<Site>, NotFound> {
        let module: &[String] = self.module_at(line, column)?;
        let graphs: Vec<Site> = self.graphs(module);
        let declared: Vec<&Declared> = self.declared_in(module);
        let free = |site: &&Site| -> bool { naming::taken(site, &graphs, &declared).is_none() };
        Ok(graphs.iter().filter(|site: &&Site| site.named.is_some()).filter(free).cloned().collect())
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

    /// Whether `module` calls `types!()`, which defines the types its named sites take.
    pub fn declares_types(&self, module: &[String]) -> bool {
        self.calls.iter().any(|call: &Call| call.module == module)
    }

    /// What takes `site`'s name before it, if `site` is named: an item of its module, or an earlier named site.
    pub fn taken(&self, site: &Site) -> Option<Rival> {
        naming::taken(site, &self.graphs(&site.module), &self.declared_in(&site.module))
    }

    /// The sites of `module` that make a sub-graph, in order.
    fn graphs(&self, module: &[String]) -> Vec<Site> {
        self.sites.iter().filter(|site: &&Site| site.module == module && site.sub_graph).cloned().collect()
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
