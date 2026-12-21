// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What the types `lithia::types!()` generates for a named sub-graph share: the link between their views
//! (spec §3.7, §4.3).

/// The views of a named type, which each of them implements alike: `<PosAccessor as Views>::Dto` is `PosDto`
/// ([spec §4.3]). `fn blank<V: Views<Dto: Default>>() -> V::Dto { V::Dto::default() }`
///
/// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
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
