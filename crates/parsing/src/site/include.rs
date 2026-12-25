// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Files a module `include!`s, whose named sites its `types!()` defines types for, and the file that includes
//! one, which tells a named site of it where its types are defined (spec §4.3).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use syn::punctuated::Punctuated;
use syn::{Expr, Lit, Macro, Token};

use super::{FileSites, Position, file_sites};

/// An `include!` item among a module's items.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Include {
    /// The inline modules around it, outermost first.
    pub(crate) module: Vec<String>,
    /// Where its macro path starts.
    pub(crate) position: Position,
    /// The file it names.
    pub(crate) target: IncludeTarget,
}

/// The file an `include!` names, as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum IncludeTarget {
    /// A string literal, a path from the including file's directory.
    Literal(String),
    /// `concat!(env!("OUT_DIR"), "/gen.rs")`: what follows the build script's output directory.
    OutDir(String),
}

impl IncludeTarget {
    /// What `include!(…)`, as `call`, names: a string literal or `concat!(env!("OUT_DIR"), "…")`.
    pub(crate) fn of(call: &Macro) -> Option<IncludeTarget> {
        let last: &syn::PathSegment = call.path.segments.last()?;
        let std: bool = call.path.segments.len() == 1
            || (call.path.segments.len() == 2
                && matches!(call.path.segments[0].ident.to_string().as_str(), "std" | "core"));
        if last.ident != "include" || !std {
            return None;
        }
        match syn::parse2::<Expr>(call.tokens.clone()).ok()? {
            Expr::Lit(syn::ExprLit { lit: Lit::Str(path), .. }) => Some(IncludeTarget::Literal(path.value())),
            Expr::Macro(concat) if concat.mac.path.is_ident("concat") => {
                let parts: Punctuated<Expr, Token![,]> =
                    concat.mac.parse_body_with(Punctuated::parse_terminated).ok()?;
                let mut parts: syn::punctuated::Iter<'_, Expr> = parts.iter();
                let Some(Expr::Macro(env)) = parts.next() else { return None };
                let var: syn::LitStr = env.mac.parse_body().ok()?;
                if !env.mac.path.is_ident("env") || var.value() != "OUT_DIR" {
                    return None;
                }
                let rest: Option<String> = parts
                    .map(|part: &Expr| match part {
                        Expr::Lit(syn::ExprLit { lit: Lit::Str(text), .. }) => Some(text.value()),
                        _ => None,
                    })
                    .collect();
                rest.map(IncludeTarget::OutDir)
            }
            _ => None,
        }
    }

    /// The file it names, from `includer`, the file it is written in; `OUT_DIR` is read from the environment.
    pub(crate) fn resolve(&self, includer: &Path) -> Option<PathBuf> {
        match self {
            IncludeTarget::Literal(path) => Some(includer.parent().unwrap_or(Path::new("")).join(path)),
            IncludeTarget::OutDir(rest) => std::env::var("OUT_DIR").ok().map(|out: String| PathBuf::from(out + rest)),
        }
    }
}

/// The file that `include!`s a file at module level: where, and whether that module calls `types!()`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Includer {
    /// The including file, as found.
    pub file: PathBuf,
    /// Where its `include!` stands.
    pub position: Position,
    /// Whether the module the `include!` stands in calls `types!()`, which defines the types of the file's sites.
    pub types: bool,
    /// Another module that includes the file and calls `types!()` where this one does not, by the place of its
    /// `include!`, `file:line:column`: a site of the file then names a type one of its modules lacks.
    pub beside: Option<String>,
}

impl Includer {
    /// Where its `include!` stands, as a message shows it: `file:line:column`.
    pub fn place(&self) -> String {
        crate::diagnostics::place(&self.file.display().to_string(), self.position)
    }
}

/// The files `module` of `sites`, the sites of `file`, `include!`s that do not call `types!()` themselves, with
/// their sites, each followed into the files it includes in turn; a file is followed once.
pub fn included(file: &Path, sites: &FileSites, module: &[String]) -> Vec<(PathBuf, std::sync::Arc<FileSites>)> {
    let mut found: Vec<(PathBuf, std::sync::Arc<FileSites>)> = Vec::new();
    let mut seen: Vec<PathBuf> = vec![canonical(file)];
    follow(file, sites, module, &mut seen, &mut found);
    found
}

/// `included`, from one file, recording what it follows in `seen` and `found`.
fn follow(
    file: &Path,
    sites: &FileSites,
    module: &[String],
    seen: &mut Vec<PathBuf>,
    found: &mut Vec<(PathBuf, std::sync::Arc<FileSites>)>,
) {
    for include in sites.includes.iter().filter(|include: &&Include| include.module == module) {
        let Some(path) = include.target.resolve(file) else { continue };
        let key: PathBuf = canonical(&path);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let Ok(inner) = file_sites(&path) else { continue };
        // A file that calls `types!()` among its own items defines its types itself.
        if inner.declares_types(&[]) {
            continue;
        }
        follow(&path, &inner, &[], seen, found);
        found.push((path, inner));
    }
}

/// The files of the package being built that may include others: those that write `include!`, found once per
/// package in this process, as a crate's build reads its package's files once, in the order of their paths.
static CANDIDATES: Mutex<BTreeMap<PathBuf, Vec<PathBuf>>> = Mutex::new(BTreeMap::new());

/// How deep below the package's directory its files are looked for.
const DEPTH: usize = 8;

/// The folders of a package's root that hold other crates' targets, which no module of its library or binaries
/// includes from: Cargo's integration tests, examples and benchmarks.
const OTHER_TARGETS: [&str; 3] = ["tests", "examples", "benches"];

/// The file of the package being built, `CARGO_MANIFEST_DIR`, whose module `include!`s `file`, if one does: one whose
/// module lacks `types!()` where another's has it, so a site names a type that module lacks, else the first by path.
pub fn includer(file: &Path) -> Option<Includer> {
    let package: PathBuf = std::env::var_os("CARGO_MANIFEST_DIR")?.into();
    includer_in(&package, file)
}

/// The file below `package` whose module `include!`s `file`, as `includer` picks it among those that do.
pub(crate) fn includer_in(package: &Path, file: &Path) -> Option<Includer> {
    let wanted: PathBuf = canonical(file);
    let candidates: Vec<PathBuf> = {
        let mut known: MutexGuard<'_, BTreeMap<PathBuf, Vec<PathBuf>>> =
            CANDIDATES.lock().unwrap_or_else(PoisonError::into_inner);
        known
            .entry(package.to_path_buf())
            .or_insert_with(|| {
                let mut files: Vec<PathBuf> = Vec::new();
                sources(package, DEPTH, true, &mut files);
                files.sort();
                files
            })
            .clone()
    };
    let mut found: Vec<Includer> = Vec::new();
    for candidate in candidates {
        let Ok(sites) = file_sites(&candidate) else { continue };
        for include in &sites.includes {
            if include.target.resolve(&candidate).is_some_and(|path: PathBuf| canonical(&path) == wanted) {
                let types: bool = sites.declares_types(&include.module);
                found.push(Includer { file: candidate.clone(), position: include.position, types, beside: None });
            }
        }
    }
    let declaring: Option<String> = found.iter().find(|includer: &&Includer| includer.types).map(Includer::place);
    let mut chosen: Includer = match found.iter().position(|includer: &Includer| !includer.types) {
        Some(lacking) => found.swap_remove(lacking),
        None => found.into_iter().next()?,
    };
    chosen.beside = declaring.filter(|_: &String| !chosen.types);
    Some(chosen)
}

/// The `.rs` files below `dir` that write `include!`, `depth` levels down at most, past hidden folders, other
/// packages, Cargo's target folders and, at the package's `root`, the folders of its tests, examples and benchmarks.
fn sources(dir: &Path, depth: usize, root: bool, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path: PathBuf = entry.path();
        let name: String = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            let skipped: bool = name == "target"
                || name.starts_with('.')
                || (root && OTHER_TARGETS.contains(&name.as_str()))
                // A package of its own, as a workspace's member below its root, or a target folder Cargo marks.
                || path.join("Cargo.toml").is_file()
                || path.join("CACHEDIR.TAG").is_file();
            if depth > 0 && !skipped {
                sources(&path, depth - 1, false, files);
            }
        } else if kind.is_file()
            && name.ends_with(".rs")
            && std::fs::read_to_string(&path).is_ok_and(|text: String| text.contains("include!"))
        {
            files.push(path);
        }
    }
}

/// `path` with its links and `..` resolved, where it exists.
fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_: std::io::Error| path.to_path_buf())
}

/// Whether `file` lies in the build script's output directory, as a generated file does.
pub fn generated(file: &Path) -> bool {
    std::env::var_os("OUT_DIR")
        .is_some_and(|out: std::ffi::OsString| canonical(file).starts_with(canonical(Path::new(&out))))
}
