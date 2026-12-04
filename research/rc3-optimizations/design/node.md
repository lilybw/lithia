<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# `node!` with outputs: a formal definition

A draft of `node!`'s entry point once a node can declare nodes inside it, for the design track's stores and
several outputs (D1–D4 in [HYPOTHESES.md](../HYPOTHESES.md)). The direction is the maintainer's
(2026-12-04): lithia stays general-purpose, and what were ports are nodes declared inside a node, so they
follow the rules every node follows. Decided points say so; the rest is proposed, and the open points are
listed at the end.

## Examples

```rust
// A derived node with two outputs and a value of its own.
let derived = node!(|input| (out_a, out_b) {
    emit { out_a: *input.get() + 5, out_b: *input.get() + 3 };
    "hi"
});
// derived: DerivedNode<&'static str>, with derived.out_a and derived.out_b: DerivedNode<i32>

// A source node whose body runs at creation and emits its outputs.
let source = node!((out_a { init: 0 }, out_b { init: 0 }) { emit { out_a: 3, out_b: 4 } });
// source: SourceNode<()>, with source.out_a and source.out_b: SourceNode<i32>, already 3 and 4

// Fields: each one a node, given by a value or by any node! form.
let a = node!(b: node!(5), c: 3);              // a.b and a.c: SourceNode<i32>
let a = node!(b: 5);                           // the same as node!(node!(b: 5))

// An output as a dependency, and renamed for the body (roadmap, spec §16).
let x = node!(|a.c| *a.c.get() * 2);
let y = node!(|a.c as c| *c.get() * 2);
```

## Syntax

EBNF; quoted text is literal, `Name`, `Type`, `Expr` and `Block` are the host language's.

```ebnf
Node       = "node!" "(" Form { "," Option } [ "," ] ")" ;

Form       = Value                                  (* a source node of a value, a function, a future or a node *)
           | Fields                                 (* a source node whose fields are nodes *)
           | Outputs Body                           (* a source node with outputs; the body runs at creation *)
           | Params [ Outputs ] Body ;              (* a derived node *)

Fields     = Field { "," Field } ;
Field      = Name ":" Expr ;                        (* a value, as node!(Expr) takes it, or a node *)

Params     = [ "async" ] [ "move" ] "|" Param { "," Param } [ "," ] "|" ;   (* at least one *)
Param      = Path [ "as" Name ] [ ":" Type ] ;      (* `as` is on the roadmap *)
Path       = Name { "." Name } ;                    (* a node, or an output of one *)

Outputs    = "(" Output { "," Output } [ "," ] ")" ;
Output     = Name [ "{" OutOption { "," OutOption } [ "," ] "}" ] ;
OutOption  = Name ":" Expr ;                        (* init, equals; as on a node *)

Body       = Expr                                   (* without Outputs *)
           | [ "async" [ "move" ] ] Block ;         (* with Outputs *)
Option     = Name [ "=" Expr ] ;                    (* init, equals, no_equals, key, batches, … *)

Emit       = "emit" "{" Name ":" Expr { "," Name ":" Expr } [ "," ] "}" ;   (* a statement in a Body *)
```

- An output list counts as one only where a block follows it. `node!((a, b))` and
  `node!((Point { x: 0 }, Size { w: 1 }))` stay source nodes of a tuple, as today; neither was valid input
  with a block after it, so no existing call changes meaning.
- After `Params`, a parenthesised list followed by a block is an output list; `|x| (a, b)` with no block
  stays a closure returning a tuple. A single output needs its parentheses too: `|x| out { … }` is already
  a closure returning the struct literal `out { … }`.
- Fields and options differ by `:` and `=`: `node!(b: 5, c: 3, key = id)`. An output's options are written
  `name: value`, a node's `name = value`.
- `emit` names only declared outputs, each at most once per `emit`.

## Types

Notation: `Source⟨τ⟩` and `Derived⟨τ⟩` are the two node kinds; `Readable⟨τ⟩` is what a dependency needs
(both kinds, and `Accessor⟨τ⟩`, the read-only view); `{ a: X, b: Y }` is a record; `X ∧ Y` is a value that
is both, with the record's fields and the node's operations.

| form | type of `node!(…)` |
|---|---|
| `v : τ` | `Source⟨τ⟩` |
| `f : () → τ` named bare | `Source⟨τ⟩`, `f` called at creation |
| `v : Future⟨τ⟩`, or `f : () → Future⟨τ⟩` named bare | `Source⟨τ⟩`, pending until the future completes |
| `n : Source⟨τ⟩` or `Derived⟨τ⟩` named bare | `n` itself (open point 2) |
| `(v)` | `Source⟨typeof v⟩`, kept as it is |
| `f₁: e₁, …, fₘ: eₘ` | `Source⟨()⟩ ∧ { fⱼ: node!(eⱼ) }` |
| `\|p₁ … pₙ\| b`, with `pᵢ : Readable⟨σᵢ⟩` and `b : τ` | `Derived⟨τ⟩` |
| `\|p₁ … pₙ\| (o₁ … oₘ) b`, with `b : τ` and each `emit` of `oⱼ` of type `τⱼ` | `Derived⟨τ⟩ ∧ { o₁: Derived⟨τ₁⟩, …, oₘ: Derived⟨τₘ⟩ }` |
| `(o₁ … oₘ) b`, with `b : τ` and each `emit` of `oⱼ` of type `τⱼ` | `Source⟨τ⟩ ∧ { o₁: Source⟨τ₁⟩, …, oₘ: Source⟨τₘ⟩ }` |

- `τⱼ` is the type every `emit` of `oⱼ` agrees on, or `init`'s type where nothing emits `oⱼ`.
- A body without a value has `τ = ()`. A node with fields or outputs and no value of its own is
  `Source⟨()⟩` or `Derived⟨()⟩`: there is no default output.

## Rules

The outputs are nodes, so the rules are the ones nodes follow, with these that say how one body feeds
several nodes.

1. **An output is a node** (decided): readable, a dependency, a stream of items (`changes()`), with a status,
   and a handle that keeps its node alive; a source output can be set and has `.accessor()` and `.setter()`
   views. Its handle is a `DerivedNode<τ>` or `SourceNode<τ>`, unless the field is a node already.
2. **`emit` is an item.** `emit { a: x }` publishes an item in which `a` is `x` and every other output and
   the node's own value keep theirs, when and how a `yield` would publish one (spec §3.6, §7.3). A
   synchronous run thus publishes all its emits and its value together, and no reader of several outputs,
   or of an output and the node, sees part of a run. An async body's emits publish as its yields would,
   and a superseded run's emits are discarded with its items.
3. **For a source output, `emit` and `set` are the same write** (decided): `source.out_a.set(4)` and
   `emit { out_a: 4 }` in its body leave the same value and run the same readers.
4. **An output not emitted keeps its value, and its readers do not run;** an emit equal to the output's
   value, by its `equals`, changes nothing. A derived output is thus a memo.
5. **The outputs share their node's status:** a pending, failed or disposed body makes every output
   pending, failed or disposed; a panic fails them all.
6. **An output is pending until it is first emitted, with `init`, or its type's default, as its value
   meanwhile** (the optimistic value of spec §8). Where the macro can see that a synchronous body emits an
   output on every path (below), the output is never pending and needs neither. An output that is not
   seen to be emitted, has no `init` and whose type has no default is a compile error that asks for
   `init`.
7. **The source form's body runs when the node is created**, as `node!(func)` does (decided): a
   synchronous body has run before `node!` returns, so `init` is never seen for an output it emits; an
   async body leaves the node pending.
8. **The derived form's body runs as any derived node's does:** first once its creation is delivered, then
   whenever a dependency changes.
9. **A node given bare is that node**, as a function given bare is called and a future given bare is
   awaited: `node!(node!(b: 5))` is `node!(b: 5)`; in parentheses it would stay a value (open point 2).

**Seeing that a body emits an output.** Synchronous or async is known from the tokens (`async`, `.await`),
and for a function or future from its type, as `node!(func)` already tells them apart. An output is seen
to be emitted when an `emit` of it is a statement at the top level of a synchronous body, with no
`return`, `?`, `break` or `continue` before it; a panic before it fails the node (rule 5), so it is no
exit. This is conservative: an output emitted on every branch of an `if` is not seen and falls to rule
6's `init` or default. An exact check exists, Rust's own analysis of initialization run on a copy of the
body in which each `emit` assigns a local that is read at every exit, but it compiles the body twice and
must rewrite `?` and early returns; it is worth it only if the conservative rule proves too strict.

## How it maps to Rust

- `node!` with fields or outputs gives a value of a type the macro defines at the call site, unnameable
  like a closure's: one field per output, and `Deref` to the node, so `derived.get()` and `derived.out_a`
  both work. A function takes the outputs it needs; the bundle as a whole passes only as a generic or
  `impl` type, as a closure does.
- Underneath, one node with one value and a stamp per output (today's ports, spec §7.6) gives rules 2, 4
  and 5 without extra work, and a write reaches only the readers of outputs that changed (O11). A real node
  per output would cost a run per output per change: the profile's `store-projections` against `store`,
  3.3× the instructions.
- An output's handle is literally `DerivedNode<τ>` or `SourceNode<τ>` (rule 1). A handle is then a node
  and an output index: 16 bytes instead of 8, and a branch in each read. `get()` returns a `Ref<τ>`, an
  `Arc` underneath (`Ref::into_arc`), so each output's value lives in an `Arc` of its own: a cell per
  output inside the node's one value, replaced together by each item. That settles D2 for outputs.
- `|b.c|` gives the body `b`, through which `b.c` is read; `|b.c as c|` gives it `c`.

## Open points

1. **What `|b.c|` depends on.** Either the output `c` alone, with `b` only reachable in the body; or `c`
   and `b`'s own value, so the node reruns when either changes. Both hold `b` alive and share its status.
2. **`node!(handle)` returns the handle** (rule 9). Today it makes a source node holding the handle; that
   behaviour would move to `node!((handle))`, as for functions and futures.
3. **Fields that depend on each other.** In `let a = node!(b: node!(|a| …), c: 5)`, Rust has no `a` inside
   its own definition. Siblings by name would work: `node!(c: 5, b: node!(|c| *c.get() + 1))`, the macro
   binding the field names; and what "a emits to b" means when `a` has no body of its own.
4. **A write to an output while the body is running.** Today a write to an async source node supersedes
   its body for good (spec §8). If an output is a node of its own, `out_a.set(5)` should not stop the body
   that feeds `out_b`; proposed: it supersedes nothing, and the body's next emit of `out_a` replaces it.
5. **Writes to derived outputs.** Spec §16 has writable derived nodes on its roadmap (Solid's writable
   memos, Angular's `linkedSignal`): a set overrides the output until its body next emits it. Derived
   outputs would take them from there.
6. **Nested outputs** (`(pos { … } (x, y))`), and **more than 62 outputs** (D5).
