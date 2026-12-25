// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The crates of lithia's ecosystem, the attributes each adds to the types lithia generates in a crate that
//! depends on it, and the path that crate reaches lithia by, read from its `Cargo.toml` ([spec §4.3]).
//!
//! [spec §4.3]: https://lilybw.com/lithia/spec/#43-site

#![warn(missing_docs)]

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use toml::{Table, Value};

#[cfg(test)]
mod tests;

/// One of the views `types!()` defines for a named sub-graph, `Pos`: the nodes, `Pos`, or `PosAccessor`,
/// `PosSetter` or `PosDto`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ViewKind {
    /// The type that holds the nodes, `Pos`.
    Own,
    /// The read-only view, `PosAccessor`.
    Accessor,
    /// The set-only view, `PosSetter`.
    Setter,
    /// The values of the `pub` sub-nodes, `PosDto`.
    Dto,
}

impl ViewKind {
    /// The name of its struct after its type's, `Pos`: none for its own, `Accessor`, `Setter` or `Dto`
    /// ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
    pub fn suffix(self) -> &'static str {
        match self {
            ViewKind::Own => "",
            ViewKind::Accessor => "Accessor",
            ViewKind::Setter => "Setter",
            ViewKind::Dto => "Dto",
        }
    }

    /// The label that names it in `types!(…)`, and the associated type of `lithia::Views` that names it: `Own`,
    /// `Accessor`, `Setter` or `Dto` ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
    pub fn label(self) -> &'static str {
        match self {
            ViewKind::Own => "Own",
            ViewKind::Accessor => "Accessor",
            ViewKind::Setter => "Setter",
            ViewKind::Dto => "Dto",
        }
    }
}

/// A crate of lithia's ecosystem: its package, and the attributes its dependents' generated types carry,
/// as written inside `#[…]`, `$crate` standing for the path a dependent names it by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EcosystemCrate {
    /// Its package's name, as a dependency's `package = "…"` gives it.
    pub package: &'static str,
    /// The attributes, each with the view it goes on or `None` for every view:
    /// `(Some(ViewKind::Dto), "derive($crate::Schema)")`.
    pub attributes: &'static [(Option<ViewKind>, &'static str)],
    /// Where it re-exports lithia-core whole, `$crate::lithia`, if it is a facade that re-exports lithia's macros:
    /// a crate that depends on it and not on lithia-core reaches lithia there ([spec §4.3]).
    ///
    /// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
    pub lithia: Option<&'static str>,
}

/// The crates of lithia's ecosystem: linbo, whose `Schema` each named type's values derive, and lita.
pub const MEMBERS: &[EcosystemCrate] = &[
    EcosystemCrate { package: "linbo", attributes: &[(Some(ViewKind::Dto), "derive($crate::Schema)")], lithia: None },
    EcosystemCrate { package: "lita", attributes: &[], lithia: None },
];

/// lithia-core's package, whose library is named `lithia`.
pub const LITHIA_PACKAGE: &str = "lithia-core";

/// How a crate reaches lithia-core: the path lithia's expansions there start with, `::lithia`, and the names of the
/// crates whose `node!` and `types!` are lithia's, `lithia` among them ([spec §4.3]).
///
/// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LithiaPath {
    path: String,
    names: Vec<String>,
}

impl LithiaPath {
    /// The path expansions name lithia by: `::lithia`, `::reactive` for a renamed dependency, `::lita::lithia`
    /// through a facade.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The crate names a path to lithia's `node!` or `types!` may start with: `lithia`, then the dependency's own
    /// name, and each facade's.
    pub fn names(&self) -> &[String] {
        &self.names
    }
}

/// `::lithia`, as a crate that depends on lithia-core by its library's name reaches it.
impl Default for LithiaPath {
    fn default() -> LithiaPath {
        LithiaPath { path: "::lithia".to_owned(), names: vec!["lithia".to_owned()] }
    }
}

/// An attribute a member adds to a crate's generated types, as written inside `#[…]`: `derive(::linbo::Schema)`,
/// or under the `cfg` that builds the dependency, `cfg_attr(feature = "schema", derive(::linbo::Schema))`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Attribute {
    package: &'static str,
    view: Option<ViewKind>,
    text: String,
}

impl Attribute {
    /// The package of the member that adds it, `linbo`.
    pub fn package(&self) -> &'static str {
        self.package
    }

    /// The view it goes on, `Some(ViewKind::Dto)`, or `None` for every view and an unnamed sub-graph's struct.
    pub fn view(&self) -> Option<ViewKind> {
        self.view
    }

    /// The attribute as written inside `#[…]`.
    pub fn as_str(&self) -> &str {
        &self.text
    }
}

impl fmt::Display for Attribute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// Why a manifest gives no attributes: it could not be read, or is not TOML.
#[derive(Debug)]
pub struct ManifestError {
    message: String,
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ManifestError {}

/// The attributes a `Cargo.toml`'s text asks of the ecosystem, `workspace` being its workspace root's, which a
/// dependency of `workspace = true` reads. `attributes("[dependencies]\nlinbo = \"0.1\"", None)`
pub fn attributes(manifest: &str, workspace: Option<&str>) -> Result<Vec<Attribute>, ManifestError> {
    let parse = |text: &str| -> Result<Table, ManifestError> {
        text.parse::<Table>()
            .map_err(|why: toml::de::Error| ManifestError { message: format!("a manifest is not TOML: {why}") })
    };
    let manifest: Table = parse(manifest)?;
    let workspace: Option<Table> = workspace.map(parse).transpose()?;
    Ok(of_tables(&manifest, workspace.as_ref()))
}

/// How the crate whose `Cargo.toml` is `manifest` reaches lithia-core, `workspace` being its workspace root's:
/// `lithia("[dependencies]\nreactive = { package = \"lithia-core\" }", None)?.path()` is `::reactive`.
pub fn lithia(manifest: &str, workspace: Option<&str>) -> Result<LithiaPath, ManifestError> {
    let parse = |text: &str| -> Result<Table, ManifestError> {
        text.parse::<Table>()
            .map_err(|why: toml::de::Error| ManifestError { message: format!("a manifest is not TOML: {why}") })
    };
    let manifest: Table = parse(manifest)?;
    let workspace: Option<Table> = workspace.map(parse).transpose()?;
    Ok(lithia_of_tables(&manifest, workspace.as_ref(), MEMBERS))
}

/// The attributes the package whose `Cargo.toml` is in `dir` asks of the ecosystem, its workspace root found
/// as Cargo finds it: by `package.workspace`, else the nearest directory above with a `[workspace]`.
pub fn read(dir: &Path) -> Result<Vec<Attribute>, ManifestError> {
    read_from(dir).map(|(read, _): (ManifestFindings, Vec<PathBuf>)| read.attributes)
}

/// The attributes the crate being compiled asks of the ecosystem, by `CARGO_MANIFEST_DIR`, read again when a
/// manifest read for them changes; none where it is not set or its manifest cannot be read.
pub fn compiled() -> Vec<Attribute> {
    match std::env::var_os("CARGO_MANIFEST_DIR") {
        Some(dir) => cached(Path::new(&dir)).attributes,
        None => Vec::new(),
    }
}

/// How the crate being compiled reaches lithia-core, by `CARGO_MANIFEST_DIR`, read again when a manifest read for
/// it changes; `::lithia` where it is not set, its manifest cannot be read or names no way to lithia ([spec §4.3]).
///
/// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
pub fn compiled_lithia() -> LithiaPath {
    match std::env::var_os("CARGO_MANIFEST_DIR") {
        Some(dir) => cached(Path::new(&dir)).lithia,
        None => LithiaPath::default(),
    }
}

/// What a package's manifests ask: the ecosystem's attributes, and the path to lithia.
#[derive(Clone, Default)]
struct ManifestFindings {
    attributes: Vec<Attribute>,
    lithia: LithiaPath,
}

/// What `compiled` found for a package's directory, and the manifests read for it, each with when it was last
/// modified.
struct Found {
    dir: PathBuf,
    read: Vec<(PathBuf, Option<SystemTime>)>,
    found: ManifestFindings,
}

/// `compiled`'s findings: rustc expands every call of a crate in one process, and rust-analyzer those of many.
static FOUND: Mutex<Vec<Found>> = Mutex::new(Vec::new());

/// What `dir`'s manifests ask, found again only where a manifest it was read from has changed; no attributes and
/// `::lithia` where its manifest cannot be read.
fn cached(dir: &Path) -> ManifestFindings {
    let mut found: MutexGuard<'_, Vec<Found>> = FOUND.lock().unwrap_or_else(PoisonError::into_inner);
    let current = |read: &[(PathBuf, Option<SystemTime>)]| -> bool {
        read.iter().all(|(path, at): &(PathBuf, Option<SystemTime>)| modified(path) == *at)
    };
    if let Some(entry) = found.iter().find(|entry: &&Found| entry.dir == dir)
        && current(&entry.read)
    {
        return entry.found.clone();
    }
    let manifest: PathBuf = dir.join("Cargo.toml");
    let (asked, paths): (ManifestFindings, Vec<PathBuf>) =
        read_from(dir).unwrap_or_else(|_: ManifestError| (ManifestFindings::default(), vec![manifest]));
    let read: Vec<(PathBuf, Option<SystemTime>)> = paths
        .into_iter()
        .map(|path: PathBuf| {
            let at: Option<SystemTime> = modified(&path);
            (path, at)
        })
        .collect();
    found.retain(|entry: &Found| entry.dir != dir);
    found.push(Found { dir: dir.to_owned(), read, found: asked.clone() });
    asked
}

/// When the file at `path` was last modified, if it exists.
fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|metadata: std::fs::Metadata| metadata.modified()).ok()
}

/// What the manifests ask, and the manifests read for it: the package's, and its workspace root's where a
/// dependency inherits from it.
fn read_from(dir: &Path) -> Result<(ManifestFindings, Vec<PathBuf>), ManifestError> {
    let path: PathBuf = dir.join("Cargo.toml");
    let manifest: Table = parsed(&path)?;
    let mut paths: Vec<PathBuf> = vec![path];
    let workspace: Option<Table> = if manifest.contains_key("workspace") || !inherits(&manifest) {
        None
    } else {
        root(dir, &manifest).map(|(path, root): (PathBuf, Table)| {
            paths.push(path);
            root
        })
    };
    let read: ManifestFindings = ManifestFindings {
        attributes: of_tables(&manifest, workspace.as_ref()),
        lithia: lithia_of_tables(&manifest, workspace.as_ref(), MEMBERS),
    };
    Ok((read, paths))
}

/// The manifest at `path`, parsed.
fn parsed(path: &Path) -> Result<Table, ManifestError> {
    let shown: std::path::Display<'_> = path.display();
    let text: String = std::fs::read_to_string(path)
        .map_err(|why: std::io::Error| ManifestError { message: format!("could not read {shown}: {why}") })?;
    text.parse::<Table>()
        .map_err(|why: toml::de::Error| ManifestError { message: format!("could not parse {shown}: {why}") })
}

/// The workspace root of the package in `dir`, by its manifest's path and the manifest: `package.workspace`'s,
/// else the nearest manifest above `dir` that has a `[workspace]`.
fn root(dir: &Path, manifest: &Table) -> Option<(PathBuf, Table)> {
    let named: Option<&str> =
        table(manifest, "package").and_then(|package: &Table| package.get("workspace")).and_then(Value::as_str);
    if let Some(named) = named {
        let path: PathBuf = dir.join(named).join("Cargo.toml");
        return parsed(&path).ok().map(|root: Table| (path, root));
    }
    dir.ancestors().skip(1).map(|above: &Path| above.join("Cargo.toml")).find_map(|path: PathBuf| {
        let root: Table = parsed(&path).ok()?;
        root.contains_key("workspace").then_some((path, root))
    })
}

/// Whether a dependency `manifest` builds or tests with inherits from its workspace, `workspace = true`.
fn inherits(manifest: &Table) -> bool {
    dependency_tables(manifest)
        .into_iter()
        .chain(tables_named(manifest, "dev-dependencies"))
        .flat_map(|(_, dependencies): (Option<&str>, &Table)| dependencies.values())
        .any(|spec: &Value| spec.get("workspace").and_then(Value::as_bool) == Some(true))
}

/// The table `key` of `table`, if it is one.
fn table<'a>(table: &'a Table, key: &str) -> Option<&'a Table> {
    table.get(key).and_then(Value::as_table)
}

/// A dependency on a member as one table declares it: the path the crate names it by, `::linbo`, and the `cfg`
/// it is built under, if any.
struct Declared {
    member: &'static EcosystemCrate,
    path: String,
    when: Option<String>,
}

/// The attributes `manifest` asks of the ecosystem, `workspace` its root's manifest, or none where it is its
/// own root or has none.
fn of_tables(manifest: &Table, workspace: Option<&Table>) -> Vec<Attribute> {
    let root: &Table = workspace.unwrap_or(manifest);
    let shared: Option<&Table> =
        table(root, "workspace").and_then(|workspace: &Table| table(workspace, "dependencies"));
    let features: Option<&Table> = table(manifest, "features");
    let mut declared: Vec<Declared> = Vec::new();
    for (target, dependencies) in dependency_tables(manifest) {
        declare(dependencies, target, shared, features, &mut declared);
    }
    render(declared)
}

/// The tables of dependencies a manifest builds, each with its target's `cfg`: `[dependencies]` and
/// `[target.'cfg(…)'.dependencies]`; dev- and build-dependencies, and a target named by its triple, are not read.
fn dependency_tables(manifest: &Table) -> Vec<(Option<&str>, &Table)> {
    tables_named(manifest, "dependencies")
}

/// The tables `name` of a manifest, `dependencies` or `dev-dependencies`, and those of its targets named by a
/// `cfg`, each with that `cfg`.
fn tables_named<'a>(manifest: &'a Table, name: &str) -> Vec<(Option<&'a str>, &'a Table)> {
    let mut tables: Vec<(Option<&str>, &Table)> =
        table(manifest, name).map(|dependencies: &Table| (None, dependencies)).into_iter().collect();
    for (spec, target) in table(manifest, "target").into_iter().flatten() {
        let cfg: Option<&str> = spec.trim().strip_prefix("cfg(").and_then(|rest: &str| rest.strip_suffix(')'));
        let dependencies: Option<&Table> = target.as_table().and_then(|target: &Table| table(target, name));
        if let (Some(cfg), Some(dependencies)) = (cfg, dependencies) {
            tables.push((Some(cfg.trim()), dependencies));
        }
    }
    tables
}

/// The package a dependency `key` of `spec` names, as written or inherited from `shared`,
/// `[workspace.dependencies]`: its `package` where it is renamed, else its key.
fn package_of<'a>(key: &'a str, spec: &'a Value, shared: Option<&'a Table>) -> &'a str {
    let detail: Option<&Table> = spec.as_table();
    let inherited: Option<&Table> = match detail.and_then(|detail: &Table| detail.get("workspace")) {
        Some(Value::Boolean(true)) => shared.and_then(|shared: &Table| table(shared, key)),
        _ => None,
    };
    [detail, inherited]
        .into_iter()
        .flatten()
        .find_map(|spec: &Table| spec.get("package").and_then(Value::as_str))
        .unwrap_or(key)
}

/// How `manifest`, with its root's `workspace`, reaches lithia-core: by its dependency on it, in `[dependencies]`,
/// `[dev-dependencies]` or a target's, else as the package itself, else through a facade of `members`.
fn lithia_of_tables(manifest: &Table, workspace: Option<&Table>, members: &[EcosystemCrate]) -> LithiaPath {
    let root: &Table = workspace.unwrap_or(manifest);
    let shared: Option<&Table> =
        table(root, "workspace").and_then(|workspace: &Table| table(workspace, "dependencies"));
    let mut direct: Option<String> = None;
    let mut facades: Vec<(String, String)> = Vec::new();
    let tables: Vec<(Option<&str>, &Table)> =
        dependency_tables(manifest).into_iter().chain(tables_named(manifest, "dev-dependencies")).collect();
    for (_, dependencies) in tables {
        for (key, spec) in dependencies {
            let package: &str = package_of(key, spec, shared);
            let name: String = key.replace('-', "_");
            if package == LITHIA_PACKAGE {
                // Unrenamed, the dependency is named by its library's name.
                direct.get_or_insert(if key == LITHIA_PACKAGE { "lithia".to_owned() } else { name });
                continue;
            }
            let facade: Option<&str> = members
                .iter()
                .find(|member: &&EcosystemCrate| member.package == package)
                .and_then(|member: &EcosystemCrate| member.lithia);
            if let Some(at) = facade
                && !facades.iter().any(|(known, _): &(String, String)| *known == name)
            {
                let path: String = at.replace("$crate", &format!("::{name}"));
                facades.push((name, path));
            }
        }
    }
    let own: bool = table(manifest, "package").and_then(|package: &Table| package.get("name")).and_then(Value::as_str)
        == Some(LITHIA_PACKAGE);
    if own {
        direct.get_or_insert_with(|| "lithia".to_owned());
    }
    let path: String = match (&direct, facades.first()) {
        (Some(name), _) => format!("::{name}"),
        (None, Some((_, path))) => path.clone(),
        (None, None) => return LithiaPath::default(),
    };
    let mut names: Vec<String> = vec!["lithia".to_owned()];
    for name in direct.into_iter().chain(facades.into_iter().map(|(name, _): (String, String)| name)) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    LithiaPath { path, names }
}

/// Adds to `out` each dependency on a member in `dependencies`, the table of `target`'s `cfg` if any, its package
/// and path as written or inherited from `shared`, `[workspace.dependencies]`, and an optional one's features.
fn declare(
    dependencies: &Table,
    target: Option<&str>,
    shared: Option<&Table>,
    features: Option<&Table>,
    out: &mut Vec<Declared>,
) {
    for (key, spec) in dependencies {
        let detail: Option<&Table> = spec.as_table();
        let package: &str = package_of(key, spec, shared);
        let Some(member) = MEMBERS.iter().find(|member: &&EcosystemCrate| member.package == package) else { continue };
        let optional: bool =
            detail.and_then(|detail: &Table| detail.get("optional")).and_then(Value::as_bool) == Some(true);
        let feature: Option<String> = optional.then(|| enabling(key, features));
        let when: Option<String> = match (target, feature) {
            (None, None) => None,
            (Some(target), None) => Some(target.to_owned()),
            (None, Some(feature)) => Some(feature),
            (Some(target), Some(feature)) => Some(format!("all({target}, {feature})")),
        };
        out.push(Declared { member, path: format!("::{}", key.replace('-', "_")), when });
    }
}

/// The `cfg` under which the optional dependency `key` is built: its own feature, which Cargo makes unless a
/// feature names it `dep:key`, else any of the features that name it so or enable a feature of it, `key/…`.
fn enabling(key: &str, features: Option<&Table>) -> String {
    let lists: Vec<(&String, Vec<&str>)> = features
        .into_iter()
        .flatten()
        .map(|(name, list): (&String, &Value)| {
            let values: Vec<&str> = list.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            (name, values)
        })
        .collect();
    let explicit: String = format!("dep:{key}");
    let named: bool = lists.iter().any(|(_, values): &(&String, Vec<&str>)| values.contains(&explicit.as_str()));
    if !named {
        return format!("feature = \"{key}\"");
    }
    // `key?/x` enables a feature of `key` only where something else builds it.
    let enables = |value: &&str| -> bool {
        *value == explicit || value.strip_prefix(key).is_some_and(|rest: &str| rest.starts_with('/'))
    };
    let enablers: Vec<String> = lists
        .iter()
        .filter(|(_, values): &&(&String, Vec<&str>)| values.iter().any(enables))
        .map(|(name, _): &(&String, Vec<&str>)| format!("feature = \"{name}\""))
        .collect();
    any(enablers)
}

/// One predicate that holds where any of `cfgs`, at least one, does.
fn any(mut cfgs: Vec<String>) -> String {
    match cfgs.len() {
        1 => cfgs.remove(0),
        _ => format!("any({})", cfgs.join(", ")),
    }
}

/// The attributes of each member by each path it is named by, once: always where a table builds it always, else
/// under any of the `cfg`s it is built under, so no derive is emitted twice.
fn render(declared: Vec<Declared>) -> Vec<Attribute> {
    let mut merged: Vec<(&'static EcosystemCrate, String, Vec<Option<String>>)> = Vec::new();
    for Declared { member, path, when } in declared {
        let same = |(other, at, _): &&mut (&'static EcosystemCrate, String, Vec<Option<String>>)| -> bool {
            other.package == member.package && *at == path
        };
        match merged.iter_mut().find(same) {
            Some((_, _, whens)) if !whens.contains(&when) => whens.push(when),
            Some(_) => {}
            None => merged.push((member, path, vec![when])),
        }
    }
    let mut attributes: Vec<Attribute> = Vec::new();
    for (member, path, whens) in merged {
        let when: Option<String> = match whens.contains(&None) {
            true => None,
            false => Some(any(whens.into_iter().flatten().collect())),
        };
        for (view, attribute) in member.attributes {
            let text: String = attribute.replace("$crate", &path);
            let text: String = match &when {
                Some(cfg) => format!("cfg_attr({cfg}, {text})"),
                None => text,
            };
            attributes.push(Attribute { package: member.package, view: *view, text });
        }
    }
    attributes
}
