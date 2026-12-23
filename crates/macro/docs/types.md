<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

Defines the types of the named sub-graphs and leaves of its module. A `node!` with outputs or fields
makes a sub-graph whose struct is unnameable, like a closure's; a `let` annotated with a bare identifier,
`let pos: Pos = node!(…)`, or a function that returns one, `fn make() -> Pos`, gives it a name to write in
signatures and fields. `types!()` reads its module's file for those sites and defines their types.

```rust
# use lithia::node;
lithia::types!();

fn make(start: u32) -> Pos {
    let pos: Pos = node!(pub x: u32 = start, pub y: u32 = 0, size: node!(pub w: u32 = 3));
    pos
}

fn count(start: u64) -> Count {
    let count: Count = node!(start as u32);
    count
}

#[lithia::main]
async fn main() {
    let pos: Pos = make(1);
    pos.x.set(5);
    assert_eq!(*pos.x.get(), 5);

    let view: PosAccessor = pos.accessor(); // read-only, its fields keeping their names
    assert_eq!(*view.x.get(), 5);
    pos.setter().y.set(9); // write-only
    assert_eq!(*pos.y.get(), 9);

    let values: PosDto = PosDto { x: 1, y: 2 }; // the `pub` values, as plain data
    assert_eq!(values.x + values.y, 3);

    let n: Count = count(4);
    assert_eq!(*n.get(), 4);
}
```

# What it defines

For each site, in a module of its own, `lithia_types`, which `types!()` brings in by a glob so that
`shop::Pos` names the type from other modules:

- A sub-graph's struct, `Pos`, and three structs beside it, its views: `PosAccessor` and `PosSetter`, which
  `accessor()` and `setter()` of a `Pos` give, and `PosDto`, the values of its `pub` sub-nodes. Each field
  has the sub-node's name, its visibility and the handle that view holds: `x: SourceHandle<u32>` in `Pos`,
  `x: Accessor<u32>` in `PosAccessor`, `x: u32` in `PosDto`. A sub-node that is not `pub` is left out of
  `PosDto`. A nested sub-graph gets types of its own, `pos::Size` and its views. Only `node!` builds the views
  of handles: their fields are read, `pos.x.get()`, and never assigned, so a sub-node stays with its host-node;
  `pos.size.clone()` takes one out.
- `pos.values()` and `pos.accessor().values()`, which clone each `pub` sub-node's value into a `PosDto` where
  all of them are `Clone`, and `pos.setter().set_values(dto)`, which writes the `pub` source sub-nodes back in
  one batch.
- A trait, `PosFields`, that the four views implement, with an associated type and a getter for each `pub`
  sub-node, so `fn width<V: PosFields>(pos: &V) -> &V::X { pos.x() }` takes any of them.
- For a leaf, as `let count: Count = node!(start as u32)`, an alias of its handle, `Count`, beside an alias of
  each of its views and of its value: `CountAccessor`, `CountSetter` and `CountDto`. A leaf's value must say
  its type, by a literal's suffix, a cast or a written type.

A site is read from its file, so its type must resolve at module level: a generic parameter, `Self` or a
type declared inside a function does not. A field given a name, `y: doubled`, takes the handle that name
was bound to, which the file says if the binding's type is written or its value says it.

# Visibility

The types are `pub` unless `types!(…)` names another visibility first, as written for its module and before
any attribute: `types!(pub(crate), Dto: #[derive(PartialEq)])`. The structs, their traits, a leaf's aliases,
the modules of nested types and the glob that brings them in all take it, so a library's own named sub-graph
need not be part of its API.

```rust
mod shop {
    # use lithia::node;
    lithia::types!(pub(crate));

    pub(crate) fn make() -> Pos {
        let pos: Pos = node!(pub x: u32 = 1);
        pos
    }
}

# #[lithia::main]
# async fn main() {
let pos: shop::Pos = shop::make();
assert_eq!(*pos.x.get(), 1);
# }
```

# Attributes

After the visibility, if any, `types!(…)` takes groups of outer attributes, separated by commas, each labelled by the view it goes on,
`Own:`, `Accessor:`, `Setter:` or `Dto:`, or by none for every view. Each view's structs, nested ones
too, carry the attributes of the unlabelled groups and of their label's. An alias takes none.

```rust
# use lithia::node;
lithia::types!(#[doc(hidden)], Dto: #[derive(Clone, Debug, PartialEq, Default)]);

# #[lithia::main]
# async fn main() {
let pos: Pos = node!(pub x: u32 = 1, pub y: u32 = 2);
let a: PosDto = PosDto { x: 1, y: 2 };
assert_eq!(a, a.clone());
# }
```

A derive goes on a struct as written, so it asks its trait of each field's type. A handle has no
`PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash` or `Default`, nor serde's traits, so such a derive belongs
on the values, `Dto:`; unlabelled, it is an error that says so. `Clone` and `Debug` are the views'
already, so a derive of either is left out of the views of handles and kept on the values.

# Rules

- `types!()` stands once in a module, among its items. One inside a function, impl, trait or `const`, or a
  second one in the module, defines nothing and is an error.
- It reads each file its module `include!`s among its items, a build script's output included, and
  defines the types of their named sites.
- A site whose module has no `types!()` is an error, and so is a type the module already declares or
  imports by name: a collision, reported naming both places, one of which is to be renamed.
- A site's `cfg`s carry over to its type. `#[cfg]` among the attributes of `types!(…)` is an error.
- Where the macro is given no file, which is what rust-analyzer gives it under its default protocol,
  `types!()` defines nothing and says so. rust-analyzer also expands it again only when the call itself
  changes or the server reloads, so a new named `let` stays unresolved in the editor until "rust-analyzer:
  Restart server". Builds are unaffected.
- Crates of lithia's ecosystem that the package depends on add their attributes to the generated structs.

The spec has the full rules: [named types](https://lilybw.com/lithia/spec/#43-site) in the site section,
and [compile errors](https://lilybw.com/lithia/spec/#46-compile-errors) for each message.
