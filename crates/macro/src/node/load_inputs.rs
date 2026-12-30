// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What the loads that a keyed node's block gives are made of: the names from outside the block that a load's
//! expression uses, directly or through the block's own locals (spec §4.7).

use std::collections::HashSet;
use std::ops::Range;

use proc_macro2::{Ident, TokenStream};
use quote::{format_ident, quote};
use syn::{Expr, Stmt};

use crate::captures::CaptureAnalyzer;

use super::hosted::as_emit;
use super::keyed::inputs_of;

/// The names one part of a block uses, binds and may change.
struct PartOfBlock {
    captures: CaptureAnalyzer,
    /// Those it binds for the parts after it.
    binds: HashSet<String>,
    /// Whether it is what an `emit` gives one output, which only reads a local that it can't change.
    is_emitted: bool,
}

impl PartOfBlock {
    fn read(is_emitted: bool, visit: impl FnOnce(&mut CaptureAnalyzer)) -> PartOfBlock {
        let mut captures: CaptureAnalyzer = CaptureAnalyzer::new();
        visit(&mut captures);
        let binds: HashSet<String> = captures.outermost();
        PartOfBlock { captures, binds, is_emitted }
    }

    /// The names it uses that it doesn't bind, the functions it calls included.
    fn used(&self) -> impl Iterator<Item = String> {
        self.captures.found.iter().map(ToString::to_string).chain(self.captures.called.iter().cloned())
    }

    fn uses(&self, name: &str) -> bool {
        self.used().any(|used: String| used == name)
    }

    /// Whether a load after it that names `name` may be made of what it does: it mentions that local, or may change that
    /// name from outside. An `emit` counts only where it changes the name, or may as the local is `changeable`.
    fn may_have_made(&self, name: &String, is_local: bool, changeable: &HashSet<String>) -> bool {
        match (self.is_emitted, is_local) {
            (true, _) => self.captures.changed.contains(name) || changeable.contains(name) && self.uses(name),
            (false, true) => self.uses(name) || self.binds.contains(name),
            (false, false) => self.captures.changed.contains(name) || self.captures.perhaps_changed.contains(name),
        }
    }
}

/// The parts of one outermost statement: one that is an `emit` has one a name it writes.
#[derive(Clone)]
struct PartsOfStatement {
    parts: Range<usize>,
    is_an_emit: bool,
}

/// What each load of a keyed node's block is made of. A local counts as what it was made from: all that the outermost
/// statements up to the load that mention it name, up to a fixed point (spec §4.7).
pub(super) struct LoadInputs {
    whole: PartOfBlock,
    parts: Vec<PartOfBlock>,
    statements: Vec<PartsOfStatement>,
    /// The statement what is lowered stands in.
    within: PartsOfStatement,
    /// Whether what is lowered stands in a `move` closure, which would take what is bound before it.
    in_move_closure: bool,
    /// What is compared as it is before the block runs.
    bound_first: Vec<Stmt>,
    /// How many expressions that give loads were met: two are two loads, whatever they are made of.
    expressions: u32,
}

impl LoadInputs {
    pub(super) fn of_block(block: &syn::Block) -> LoadInputs {
        let whole: PartOfBlock = PartOfBlock::read(false, |captures: &mut CaptureAnalyzer| captures.block(block));
        let mut parts: Vec<PartOfBlock> = Vec::new();
        let mut statements: Vec<PartsOfStatement> = Vec::new();
        for stmt in &block.stmts {
            let first: usize = parts.len();
            let emit: Option<&syn::ExprStruct> = match stmt {
                Stmt::Expr(expr, _) => as_emit(expr),
                _ => None,
            };
            match emit {
                Some(emit) => parts.extend(emit.fields.iter().map(|field: &syn::FieldValue| {
                    PartOfBlock::read(true, |captures: &mut CaptureAnalyzer| captures.expr(&field.expr))
                })),
                None => parts.push(PartOfBlock::read(false, |captures: &mut CaptureAnalyzer| captures.stmt(stmt))),
            }
            statements.push(PartsOfStatement { parts: first..parts.len(), is_an_emit: emit.is_some() });
        }
        let within: PartsOfStatement = PartsOfStatement { parts: 0..0, is_an_emit: false };
        LoadInputs { whole, parts, statements, within, in_move_closure: false, bound_first: Vec::new(), expressions: 0 }
    }

    /// What follows stands in the block's outermost statement `statement`.
    pub(super) fn enter(&mut self, statement: usize) {
        self.within = self.statements[statement].clone();
    }

    /// What follows stands in an `emit`: its first part, where it is the outermost statement itself.
    pub(super) fn enter_emit(&mut self) -> Option<usize> {
        std::mem::take(&mut self.within.is_an_emit).then_some(self.within.parts.start)
    }

    /// What follows stands in a closure, a `move` one if it `owns`; what `leave_closure` takes.
    pub(super) fn enter_closure(&mut self, owns: bool) -> bool {
        let within: bool = self.in_move_closure;
        self.in_move_closure = within || owns;
        within
    }

    pub(super) fn leave_closure(&mut self, before: bool) {
        self.in_move_closure = before;
    }

    /// What the load that `written` gives is compared by, where it stands in `part`, or else anywhere in the statement
    /// entered: a name from outside as it is there, but one that a local was made from as it is before the block runs.
    pub(super) fn made_of(&mut self, written: &Expr, part: Option<usize>) -> TokenStream {
        let load: PartOfBlock = PartOfBlock::read(true, |captures: &mut CaptureAnalyzer| captures.expr(written));
        let used: &CaptureAnalyzer = &load.captures;
        let expression: u32 = self.expressions;
        self.expressions += 1;
        if !load.used().any(|name: String| self.whole.captures.bound.contains(&name)) {
            return inputs_of(expression, &used.found, used.uses_self, &used.evaluated());
        }
        let made_from: Vec<&PartOfBlock> = self.leading_to(&load, part.unwrap_or(self.within.parts.end - 1));
        let is_reached = |name: &&Ident| made_from.iter().any(|part: &&PartOfBlock| part.uses(&name.to_string()));
        let outside: Vec<Ident> = self.whole.captures.found.iter().filter(is_reached).cloned().collect();
        let uses_self: bool = made_from.iter().any(|part: &&PartOfBlock| part.captures.uses_self);
        let evaluated: HashSet<String> =
            made_from.iter().flat_map(|part: &&PartOfBlock| part.captures.evaluated()).collect();
        let lithia: TokenStream = crate::krate::lithia();
        let perhaps_local = |name: &Ident| self.whole.captures.perhaps_bound.contains(&name.to_string());
        if self.in_move_closure || outside.iter().any(perhaps_local) {
            return quote!(#lithia::__private::CapturedComparisonInputs::equal_to_none());
        }
        let inputs: TokenStream = inputs_of(expression, &outside, uses_self, &evaluated);
        let bound: Ident = format_ident!("__lithia_made_of_{}", self.bound_first.len());
        self.bound_first.push(syn::parse_quote!(let #bound = #inputs;));
        quote!(::core::clone::Clone::clone(&#bound))
    }

    /// The parts up to `last` that what `load` names was made from: `last` itself, then each that may have made one of the
    /// names reached, until none is left.
    fn leading_to(&self, load: &PartOfBlock, last: usize) -> Vec<&PartOfBlock> {
        let upto: &[PartOfBlock] = &self.parts[..=last];
        let is_local = |name: &String| upto.iter().any(|part: &PartOfBlock| part.binds.contains(name));
        let changeable: HashSet<String> = changeable_after(upto);
        let mut reached: HashSet<String> = load.used().collect();
        let mut left: Vec<&PartOfBlock> = upto.iter().collect();
        let mut taken: Vec<&PartOfBlock> = Vec::new();
        let mut next: Option<usize> = Some(last);
        while let Some(at) = next {
            let part: &PartOfBlock = left.remove(at);
            reached.extend(part.used());
            reached.extend(part.binds.iter().cloned());
            taken.push(part);
            next = left.iter().position(|part: &&PartOfBlock| {
                reached.iter().any(|name: &String| part.may_have_made(name, is_local(name), &changeable))
            });
        }
        taken
    }

    /// What is compared as it is before the block runs, to stand before its first statement.
    pub(super) fn bound_first(self) -> Vec<Stmt> {
        self.bound_first
    }
}

/// The locals `parts` bind through which a later part may change what they hold, without a word of it: those bound with
/// `mut`, and each bound where one of those, or a name from outside, is lent to be changed.
fn changeable_after(parts: &[PartOfBlock]) -> HashSet<String> {
    let mut changeable: HashSet<String> = HashSet::new();
    for part in parts {
        let may_borrow: bool =
            part.used().any(|name: String| changeable.contains(&name) || part.captures.changed.contains(&name));
        let is_changeable = |name: &&String| may_borrow || part.captures.bound_mut.contains(*name);
        let bound: Vec<String> = part.binds.iter().filter(is_changeable).cloned().collect();
        changeable.extend(bound);
    }
    changeable
}
