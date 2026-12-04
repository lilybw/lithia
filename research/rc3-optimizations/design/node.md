<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `node!` with outputs: a formal definition

A draft of `node!`'s entry point once a node can declare nodes inside it, for the design track's stores and
several outputs (D1–D4 in [HYPOTHESES.md](../HYPOTHESES.md)). The direction is the maintainer's
(2026-12-04): lithia stays general-purpose, and a port is a convenient way to declare nodes inside a node,
so it follows the rules every node follows. What follows is a proposal; the open points are marked.

## Example

```rust
let derived = node!(|input| (out_a, out_b) {
    emit { out_a: *input.get() + 5, out_b: *input.get() + 3 };
    "hi"
});
// derived: a DerivedNode<&'static str> that also has
//   derived.out_a: a derived node of i32
//   derived.out_b: a derived node of i32

let source = node!((out_a { init: 0 }, out_b { init: 0 }) { emit { out_a: 3, out_b: 4 } });
// source: a SourceNode<()> with two source nodes of i32, source.out_a and source.out_b
```

The source form is to the derived form what `node!(func)` is to `node!(|x| …)`: a body with no
dependencies, run when the node is created.

## Syntax

EBNF; quoted text is literal, `Name`, `Type` and `Expr` are the host language's.

```ebnf
Node       = "node!" "(" Form { "," Option } [ "," ] ")" ;

Form       = Value                                  (* a source node of a value, a function or a future *)
           | Outputs Body                           (* a source node with outputs; the body runs at creation *)
           | Params [ Outputs ] Body ;              (* a derived node *)

Params     = [ "async" ] [ "move" ] "|" Param { "," Param } [ "," ] "|" ;   (* at least one *)
Param      = Name [ ":" Type ] ;

Outputs    = "(" Output { "," Output } [ "," ] ")" ;
Output     = Name [ "{" OutOption { "," OutOption } [ "," ] "}" ] ;
OutOption  = Name ":" Expr ;                        (* init, equals; as on a node *)

Body       = Expr                                   (* without Outputs *)
           | [ "async" [ "move" ] ] Block ;         (* with Outputs, a block *)
Option     = Name [ "=" Expr ] ;                    (* init, equals, no_equals, key, batches, … *)

Emit       = "emit" "{" Name ":" Expr { "," Name ":" Expr } [ "," ] "}" ;   (* a statement in a Body *)
```

- `Outputs` is an output list only where a block follows it. `node!((a, b))` and
  `node!((Point { x: 0 }, Size { w: 1 }))` stay source nodes of a tuple, as today; neither form was valid
  input with a block after it, so no existing call changes meaning.
- After `Params`, a parenthesised list followed by a block is an output list; `|x| (a, b)` with no block
  stays a closure returning a tuple.
- An output's options are written `name: value`, a node's `name = value`, as today.
- `emit` names only declared outputs, each at most once per `emit`.

## Types

Notation: `Source⟨τ⟩` and `Derived⟨τ⟩` are the two node kinds; `Readable⟨τ⟩` is what a dependency needs
(both kinds, and `Accessor⟨τ⟩`, the read-only view); `{ a: X, b: Y }` is a record; `X ∧ Y` is a value
that is both, with the record's fields and the node's operations.

| form | type of `node!(…)` |
|---|---|
| `v : τ` | `Source⟨τ⟩` |
| `f : () → τ` named bare | `Source⟨τ⟩`, `f` called at creation |
| `v : Future⟨τ⟩`, or `f : () → Future⟨τ⟩` named bare | `Source⟨τ⟩`, pending until the future completes |
| `(v)` | `Source⟨typeof v⟩`, kept as it is |
| `\|p₁ … pₙ\| b`, with `pᵢ : Readable⟨σᵢ⟩` and `b : τ` | `Derived⟨τ⟩` |
| `\|p₁ … pₙ\| (o₁ … oₘ) b`, with `b : τ` and each `emit` of `oⱼ` of type `τⱼ` | `Derived⟨τ⟩ ∧ { o₁: Derived⟨τ₁⟩, …, oₘ: Derived⟨τₘ⟩ }` |
| `(o₁ … oₘ) b`, with `b : τ` and each `emit` of `oⱼ` of type `τⱼ` | `Source⟨τ⟩ ∧ { o₁: Source⟨τ₁⟩, …, oₘ: Source⟨τₘ⟩ }` |

- `τⱼ` is the type every `emit` of `oⱼ` agrees on, or `init`'s type where nothing emits `oⱼ`.
- A body without a value has `τ = ()`.
- An output starts with its `init`, otherwise `τⱼ`'s default; an output whose type has no default needs
  `init` (as spec §4.4 has it for a node).

## Rules

The outputs are nodes, so the rules are the ones nodes follow, with three that say how one body feeds
several nodes.

1. **An output is a node to whoever uses it:** readable, a dependency, a stream of items (`changes()`),
   with a status, and a handle that keeps its node alive. A source output can be set, and has
   `.accessor()` and `.setter()` views.
2. **`emit` is an item.** `emit { a: x }` publishes an item in which `a` is `x` and every other output
   and the node's own value keep theirs: when and how a `yield` would publish one (spec §3.6, §7.3). So a
   synchronous run publishes all its emits and its value together, and no reader of several outputs, or
   of an output and the node, ever sees part of a run. An async body's emits publish as its yields would.
3. **An output not emitted keeps its value, and its readers do not run;** an emit equal to the output's
   value, by its `equals`, changes nothing. This is what makes a derived output a memo.
4. **The outputs share their node's status.** A pending, failed or disposed body makes every output
   pending, failed or disposed; a panic fails them all.
5. **A source output written from outside** (`source.out_a.set(5)`) is a write of that output alone: the
   other outputs keep their values, and nothing reruns but its readers.
6. **The source form's body runs when the node is created**, as `node!(func)` does: a synchronous body
   has run before `node!` returns, so an output it emits starts with the emitted value, and `init` is the
   value of an output it does not emit; an async body leaves the node pending, its outputs at `init`
   until emitted.
7. **The derived form's body runs as any derived node's does:** first once its creation is delivered,
   then whenever a dependency changes.

## How it maps to Rust

- `node!` with outputs gives a value of a type the macro defines at the call site, unnameable like a
  closure's: one field per output, and `Deref` to the node, so `derived.get()` and `derived.out_a` both
  work. A function takes the outputs it needs; the bundle as a whole passes only as a generic or `impl`
  type, as a closure does.
- Underneath, one node with one value and a stamp per output (today's ports, spec §7.6) gives rules 2–4
  without extra work, and a write reaches only the readers of outputs that changed (O11). The same
  semantics built from a real node per output would cost a run per output per change: the profile's
  `store-projections` against `store`, 3.3× the instructions.
- Whether `out_a` is literally a `DerivedNode<i32>` or a type that acts like one (open point 2) decides
  how its value is stored: `get()` returns a `Ref<i32>`, an `Arc` underneath (`Ref::into_arc`), so a
  literal `DerivedNode<i32>` needs each output's value in an `Arc` of its own: a cell per output inside
  the one value, swapped together by each item (D2).

## Open points

1. **When the source form's body runs.** Rule 6 runs it at creation, as `node!(func)` does; then an
   emitted output's `init` is never seen. If `init` is to be seen first, the body runs as a first run
   after creation instead.
2. **What an output's handle is:** literally `DerivedNode<τ>` and `SourceNode<τ>` (a handle of a node and
   an output index, 16 bytes instead of 8, a branch in each read, each output in its own `Arc`), or
   `DerivedPort<τ>` and `SourcePort<τ>`, which act alike through the same traits.
3. **A dependency on an output** inside `|…|`: spec §3.1 allows only plain names, so `|derived.out_a|` is
   new syntax (bound in the body as `out_a`?), against binding a name first.
4. **A body per output** for the source form, if that was meant, beside or instead of one body for the
   node.
5. **Nested outputs** (`(pos { … } (x, y))`), and whether `node!(x: 0.0, y: 0.0)`, the short form asked
   about on 2026-12-03, stays as sugar for `node!((x { init: 0.0 }, y { init: 0.0 }) {})`.
6. **More than 62 outputs** (D5).
