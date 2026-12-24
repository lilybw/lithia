// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The bindings of a file as its walk reads them, and the resolver that finds the one a name used at a
//! position refers to: a `let`, a parameter or a field before it, or none it can read (spec §4.3).

use std::cell::Cell;
use std::collections::HashMap;

use proc_macro2::Span;
use syn::ext::IdentExt;
use syn::visit::{self, Visit};
use syn::{Expr, Ident, Lit, Pat, PatIdent, PatType, ReturnType, Type, UnOp};

use super::Position;
use crate::input::{Form, NodeInput, OptionArg};
use crate::macros::is_node_macro;
use crate::syntax::ungroup_all;

/// How many bindings `FileSites::follow` goes through, from `e` to `d` in `let e = d.clone()`, before it stops.
pub const MAX_FOLLOW_DEPTH: usize = 8;

/// What binds a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoundBy {
    /// `let name = …`, `let mut name: T = …` or `let name;`.
    Let,
    /// A parameter of a function or a closure, `name: T` or `name`.
    Param,
    /// A field before the use in the same `node!` of fields, `name: T = form`; its type is its node's value's.
    Field,
    /// Any other pattern: a tuple's, a `match` arm's, `if let`'s, `while let`'s or `for`'s.
    Pattern,
}

/// How a binding's value is reached from another name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingRoute {
    /// The name itself, moved: `let e = d;`.
    Move,
    /// `d.clone()`.
    Clone,
    /// `&d` or `&mut d`.
    Borrow,
    /// `d.accessor()`.
    Accessor,
}

/// A binding's value, as far as the resolver reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindingInit {
    /// None, or one it does not read: a parameter's, a pattern's, a call's.
    Unread,
    /// A literal and the type it says: its suffix's, `bool`, `char`, `u8` or `&'static str`; `None` for an
    /// unsuffixed number, whose type rustc infers.
    Literal(Option<String>),
    /// A cast, `x as T`, and the type it names.
    Cast(String),
    /// Another name, used at `at`, and how the value is reached from it.
    Name {
        /// The name, without `r#`.
        name: String,
        /// Where it is used.
        at: Position,
        /// How the value is reached from it.
        via: BindingRoute,
    },
    /// A `node!` call, by what it makes.
    Node(BoundNodeForm),
}

/// What a `node!` call makes, as its input is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BoundNodeForm {
    /// A source node of a value, or the node given as the value; `kept` for one in parentheses, `node!((v))`,
    /// which is taken as it is.
    Value {
        /// The value, read as a binding's is.
        value: Box<BindingInit>,
        /// Whether it is written in parentheses.
        kept: bool,
    },
    /// A derived node of a closure, and its value's type if written, `|x|: T { … }` or `|x| -> T { … }`, or
    /// said by its `init`.
    Derived(Option<String>),
    /// An async source node, `node!(async { … })`, and its value's type if its `init` says it.
    Async(Option<String>),
    /// A sub-graph, and the bare type its `let` names it by, if any: `Size` in `let s: Size = node!(…)`.
    Graph(Option<String>),
}

/// A binding as its file writes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bound {
    /// Where its name is written.
    pub position: Position,
    /// What binds it.
    pub by: BoundBy,
    /// Its type as written, `DerivedHandle<u32>`: a `let`'s or a parameter's, or a field's value's.
    pub ty: Option<String>,
    /// What it is bound to.
    pub init: BindingInit,
}

/// What a name used at a position refers to, as `FileSites::resolve` finds it
/// ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolution {
    /// A binding the walk reads.
    Bound(Bound),
    /// The use stands inside a call of another macro, by its path's last segment, which may bind names
    /// the walk cannot see.
    InMacro(String),
    /// Nothing before the use in its item binds the name: it names an item, an import, or nothing.
    Unbound,
}

/// One step of `FileSites::follow`: a name, where it is used, and what binds it there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindingStep {
    /// The name, without `r#`.
    pub name: String,
    /// Where it is used.
    pub at: Position,
    /// What binds it there.
    pub resolution: Resolution,
}

/// What a scope is, which decides how far a name used in it is looked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Region {
    /// An item's, a function's, impl's, trait's, `const`'s or `static`'s: the names bound around it are not seen.
    Item,
    /// A block's, closure's, arm's or `node!` call's: the names bound around it are seen.
    Open,
    /// A call of another macro, by its path's last segment: no name used in it is resolved.
    Macro(String),
}

/// A region of the file, from `start` up to `end`.
#[derive(Debug)]
struct Scope {
    start: Position,
    end: Position,
    region: Region,
}

/// A name bound in a scope, seen from `from` on.
#[derive(Debug)]
struct Binding {
    scope: usize,
    name: String,
    from: Position,
    bound: Bound,
}

/// The scopes of a file and the names bound in them, as owned data, indexed once the walk is done so a name is
/// resolved in steps that do not grow with the file.
#[derive(Debug, Default)]
pub(super) struct Scopes {
    scopes: Vec<Scope>,
    bindings: Vec<Binding>,
    /// The scopes in the order they start; of two that start together, the outer first.
    by_start: Vec<usize>,
    /// The innermost scope around each scope, by its number.
    parent: Vec<Option<usize>>,
    /// Each scope's bindings of each name, in the order they are seen from.
    by_name: HashMap<usize, HashMap<String, Vec<usize>>>,
}

thread_local! {
    /// The scopes and bindings this thread's resolutions have looked at.
    static LOOKED: Cell<usize> = const { Cell::new(0) };
}

/// The scopes and bindings the resolutions of names on this thread have looked at, for tests of what reading a file
/// costs: each resolution looks at the scopes around its use and the bindings of its name there.
#[doc(hidden)]
pub fn looked_at() -> usize {
    LOOKED.with(Cell::get)
}

/// Counts `steps` more scopes or bindings looked at.
fn looked(steps: usize) {
    LOOKED.with(|looked: &Cell<usize>| looked.set(looked.get() + steps));
}

impl Scopes {
    /// Records a scope from `start` up to `end`, and returns its number.
    pub(super) fn open(&mut self, start: Position, end: Position, region: Region) -> usize {
        self.scopes.push(Scope { start, end, region });
        self.scopes.len() - 1
    }

    /// Where the scope `scope` starts.
    pub(super) fn start(&self, scope: usize) -> Position {
        self.scopes[scope].start
    }

    /// Binds `name` in `scope`, seen from `from` on.
    pub(super) fn bind(&mut self, scope: usize, name: &Ident, from: Position, bound: Bound) {
        self.bindings.push(Binding { scope, name: name.unraw().to_string(), from, bound });
    }

    /// Indexes the scopes by where they start and by what they nest in, and their bindings by name; the walk calls
    /// it once it has recorded every scope and binding.
    pub(super) fn index(&mut self) {
        // Scopes nest, so of two that start together the one that ends later is the outer, and of two alike the one
        // recorded later is inside the other.
        let mut by_start: Vec<usize> = (0..self.scopes.len()).collect();
        by_start.sort_by(|a: &usize, b: &usize| {
            let (one, other): (&Scope, &Scope) = (&self.scopes[*a], &self.scopes[*b]);
            one.start.cmp(&other.start).then(other.end.cmp(&one.end)).then(a.cmp(b))
        });
        let mut parent: Vec<Option<usize>> = vec![None; self.scopes.len()];
        let mut open: Vec<usize> = Vec::new();
        for index in &by_start {
            let scope: &Scope = &self.scopes[*index];
            while let Some(outer) = open.last().map(|outer: &usize| &self.scopes[*outer]) {
                if outer.start <= scope.start && scope.end <= outer.end {
                    break;
                }
                open.pop();
            }
            parent[*index] = open.last().copied();
            open.push(*index);
        }
        let mut by_name: HashMap<usize, HashMap<String, Vec<usize>>> = HashMap::new();
        for (index, binding) in self.bindings.iter().enumerate() {
            by_name.entry(binding.scope).or_default().entry(binding.name.clone()).or_default().push(index);
        }
        // A stable sort keeps the later of two bindings seen from one position last, which shadows the other.
        for list in by_name.values_mut().flat_map(HashMap::values_mut) {
            list.sort_by_key(|binding: &usize| self.bindings[*binding].from);
        }
        (self.by_start, self.parent, self.by_name) = (by_start, parent, by_name);
    }

    /// The scopes around `at`, innermost first: the last scope to start at or before it is the innermost around it
    /// or one inside that, so they are it and the scopes it nests in that hold `at`.
    fn chain(&self, at: Position) -> Vec<usize> {
        let started: usize = self.by_start.partition_point(|index: &usize| self.scopes[*index].start <= at);
        let mut chain: Vec<usize> = Vec::new();
        let mut next: Option<usize> = started.checked_sub(1).map(|last: usize| self.by_start[last]);
        while let Some(index) = next {
            looked(1);
            let scope: &Scope = &self.scopes[index];
            if scope.start <= at && at < scope.end {
                chain.push(index);
            }
            next = self.parent[index];
        }
        chain
    }

    /// What `name`, used at `at`, refers to: the latest binding of it seen there, innermost scope first,
    /// up to the item it stands in. A use inside another macro's call is not resolved.
    pub(super) fn resolve(&self, name: &str, at: Position) -> Resolution {
        let name: &str = name.strip_prefix("r#").unwrap_or(name);
        let chain: Vec<usize> = self.chain(at);
        let inside: Option<&String> = chain.iter().find_map(|index: &usize| match &self.scopes[*index].region {
            Region::Macro(name) => Some(name),
            _ => None,
        });
        if let Some(call) = inside {
            return Resolution::InMacro(call.clone());
        }
        for index in chain {
            let bound: &[usize] = self
                .by_name
                .get(&index)
                .and_then(|names: &HashMap<String, Vec<usize>>| names.get(name))
                .map_or(&[], Vec::as_slice);
            looked(1);
            let seen: usize = bound.partition_point(|binding: &usize| self.bindings[*binding].from <= at);
            let found: Option<&Binding> = seen.checked_sub(1).map(|latest: usize| &self.bindings[bound[latest]]);
            if let Some(binding) = found {
                return Resolution::Bound(binding.bound.clone());
            }
            if self.scopes[index].region == Region::Item {
                break;
            }
        }
        Resolution::Unbound
    }
}

/// The position a span starts at, counted from 1.
pub(super) fn start(span: Span) -> Position {
    let start: proc_macro2::LineColumn = span.start();
    Position { line: start.line, column: start.column + 1 }
}

/// The position just past a span's end, counted from 1.
pub(super) fn end(span: Span) -> Position {
    let end: proc_macro2::LineColumn = span.end();
    Position { line: end.line, column: end.column + 1 }
}

/// The identifier and annotation of a pattern that binds one name, `x`, `mut x` or `x: T`.
pub(super) fn simple(pat: &Pat) -> Option<(&Ident, Option<&Type>)> {
    let (pat, ty): (&Pat, Option<&Type>) = match pat {
        Pat::Type(PatType { pat, ty, .. }) => (pat, Some(ty)),
        other => (other, None),
    };
    match pat {
        Pat::Ident(PatIdent { by_ref: None, subpat: None, ident, .. }) => Some((ident, ty)),
        _ => None,
    }
}

/// Every name a pattern binds, `a` and `b` in `(a, Some(b))`, not looking into the expressions in it.
pub(super) fn pattern_names(pat: &Pat) -> Vec<Ident> {
    /// Collects the identifiers of a pattern.
    struct Names(Vec<Ident>);
    impl<'ast> Visit<'ast> for Names {
        fn visit_pat_ident(&mut self, pat: &'ast PatIdent) {
            self.0.push(pat.ident.clone());
            visit::visit_pat_ident(self, pat);
        }

        fn visit_expr(&mut self, _: &'ast Expr) {}
    }
    let mut names: Names = Names(Vec::new());
    names.visit_pat(pat);
    names.0
}

/// The type a literal says, as a binding's `BindingInit::Literal` holds it.
fn literal_type(lit: &Lit) -> Option<String> {
    match lit {
        Lit::Int(int) if !int.suffix().is_empty() => Some(int.suffix().to_owned()),
        Lit::Float(float) if !float.suffix().is_empty() => Some(float.suffix().to_owned()),
        Lit::Bool(_) => Some("bool".to_owned()),
        Lit::Char(_) => Some("char".to_owned()),
        Lit::Byte(_) => Some("u8".to_owned()),
        Lit::Str(_) => Some("&'static str".to_owned()),
        Lit::ByteStr(bytes) => Some(format!("&'static [u8; {}]", bytes.value().len())),
        Lit::CStr(_) => Some("&'static ::core::ffi::CStr".to_owned()),
        _ => None,
    }
}

/// A bare identifier as an expression, `d`: its identifier.
pub(super) fn bare(expr: &Expr) -> Option<&Ident> {
    let Expr::Path(path) = ungroup_all(expr) else { return None };
    let segments: &syn::punctuated::Punctuated<syn::PathSegment, syn::Token![::]> = &path.path.segments;
    let plain: bool = path.qself.is_none() && path.path.leading_colon.is_none() && segments.len() == 1;
    (plain && segments[0].arguments.is_none()).then(|| &segments[0].ident)
}

/// `expr` as another name and how it is reached, if it is a bare identifier.
fn name_of(expr: &Expr, via: BindingRoute) -> BindingInit {
    match bare(expr) {
        Some(ident) => BindingInit::Name { name: ident.unraw().to_string(), at: start(ident.span()), via },
        None => BindingInit::Unread,
    }
}

/// What a binding's value, `expr`, is, as far as the resolver reads it.
pub(super) fn init_of(expr: &Expr) -> BindingInit {
    match ungroup_all(expr) {
        Expr::Lit(lit) => BindingInit::Literal(literal_type(&lit.lit)),
        Expr::Unary(unary) if matches!(unary.op, UnOp::Neg(_)) && matches!(ungroup_all(&unary.expr), Expr::Lit(_)) => {
            init_of(&unary.expr)
        }
        Expr::Paren(paren) => init_of(&paren.expr),
        // A cast says the type it names, whatever its operand's (spec §4.3).
        Expr::Cast(cast) => BindingInit::Cast(super::walk::type_text(&cast.ty)),
        path @ Expr::Path(_) => name_of(path, BindingRoute::Move),
        Expr::Reference(reference) => name_of(&reference.expr, BindingRoute::Borrow),
        Expr::MethodCall(call) if call.args.is_empty() && call.turbofish.is_none() => {
            match call.method.to_string().as_str() {
                "clone" => name_of(&call.receiver, BindingRoute::Clone),
                "accessor" => name_of(&call.receiver, BindingRoute::Accessor),
                _ => BindingInit::Unread,
            }
        }
        Expr::Macro(call) if is_node_macro(&call.mac.path) => match syn::parse2::<NodeInput>(call.mac.tokens.clone()) {
            Ok(input) => BindingInit::Node(shape(&input)),
            Err(_) => BindingInit::Unread,
        },
        _ => BindingInit::Unread,
    }
}

/// What a `node!` input makes, as written.
pub(super) fn shape(input: &NodeInput) -> BoundNodeForm {
    if input.hosted.is_some() {
        return BoundNodeForm::Graph(None);
    }
    match input.form() {
        Ok(Form::Derived(closure)) => {
            let returned: Option<&Type> = match &closure.output {
                ReturnType::Type(_, ty) => Some(ty),
                ReturnType::Default => None,
            };
            let written: Option<String> = input.ty.as_ref().or(returned).map(super::walk::type_text);
            BoundNodeForm::Derived(written.or_else(|| init_type(input)))
        }
        Ok(Form::AsyncSource(_)) => BoundNodeForm::Async(init_type(input)),
        Ok(Form::Source(value)) => match ungroup_all(value) {
            Expr::Paren(paren) => BoundNodeForm::Value { value: Box::new(init_of(&paren.expr)), kept: true },
            other => BoundNodeForm::Value { value: Box::new(init_of(other)), kept: false },
        },
        _ => BoundNodeForm::Value { value: Box::new(BindingInit::Unread), kept: false },
    }
}

/// The type an input's `init` says, a literal's or a cast's, which is its node's value's type (spec §4.3).
fn init_type(input: &NodeInput) -> Option<String> {
    let init: &Expr = input.options.iter().find(|option: &&OptionArg| option.name == "init")?.value.as_ref()?;
    match init_of(init) {
        BindingInit::Literal(ty) => ty,
        BindingInit::Cast(ty) => Some(ty),
        _ => None,
    }
}
