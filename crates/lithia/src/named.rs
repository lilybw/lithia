// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What the types `lithia::types!()` generates for a named sub-graph share: the link between their views
//! (spec §3.7, §4.3).

/// The views of a named type, which each of them implements alike: `<PosAccessor as Views>::Dto` is `PosDto`
/// (spec §4.3). `fn blank<V: Views<Dto: Default>>() -> V::Dto { V::Dto::default() }`
pub trait Views {
    /// The type that holds the nodes, `Pos`.
    type Own;
    /// The read-only view, `PosAccessor`.
    type Accessor;
    /// The set-only view, `PosSetter`.
    type Setter;
    /// The values of the `pub` sub-nodes, `PosDto`.
    type Dto;
}

/// Clones `value` for a body, recorded as a capture its body only reads (spec §4.2).
#[doc(hidden)]
pub fn read_only_clone<T: Clone>(value: &T) -> T {
    crate::expand::capture::read_only(|| value.clone())
}

/// Stands for a sub-node's type a named site does not write, which `node!` reports at the sub-node.
#[doc(hidden)]
pub enum Untyped {}

/// A function pointer's output, through which stable Rust names `!`, the type of what never completes.
trait Output {
    /// The function's output.
    type Output;
}

impl<T> Output for fn() -> T {
    type Output = T;
}

/// `!`, the value of a body that never completes, such as one ending in `loop {}` or `panic!()`.
type Never = <fn() -> ! as Output>::Output;

/// The value a named sub-graph's body ends with where its host-node holds `()`: `()`, or none (spec §4.3).
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "a named sub-graph's host-node holds `()` unless its type is written: `|n|: T (…)`",
    label = "this value is not `()`",
    note = "write the host-node's type after its parameters, as `|n|: u32 (a, b) {{ … }}`, or end the body with `;`"
)]
pub trait UnitHost {}

#[diagnostic::do_not_recommend]
impl UnitHost for () {}

#[diagnostic::do_not_recommend]
impl UnitHost for Never {}

/// Checks the value a named sub-graph's body ends with, where its host-node holds `()` (spec §4.3).
#[doc(hidden)]
pub fn unit_host<T: UnitHost>(_: T) {}
