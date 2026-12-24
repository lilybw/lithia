<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# syntax-parts: the record's parameters are the parts `node!` writes

The third experiment of the [node-size round](../README.md), on `rc4/research/node-size/syntax-parts`, on top of
[compile-time-parts](../compile-time-parts/README.md). Its bundle is the hub's
`research/node-size/syntax-parts/BUNDLE.md`; this file fixes the predictions before the engine changes (protocol
step 6.2). The write-up follows below once the results exist.

| | |
|---|---|
| base | `526dc97`, `rc4/feature/drop-yield`: `research-and-development` without `yield`, with `SourceHandle` and `DerivedHandle` |
| parent | `211c1cf`: compile-time-parts (`7c4c81e`) with the base merged in; `check.py` passes on it (771 tests) |
| instrument | the hub's profiling suite at `39a09f5`, with the base's two changes to it: `35e283c` (the layout stage and the write group find `SourceHandle` and `DerivedHandle`; the hold program no longer names the handle) and `27c4d30` (the compile stage drops the generator form, which `node!` no longer has) |

## The parent and the base

`run.py --engine 211c1cf --against 526dc97 --own-bench --label parent --stages layout,allocations,compile --cases
create,store-create,create-writer,hub-drop,mesh-create`, in [profile/parent](profile/parent/diff.md); lithia-bench's
`spec` table three times each, alternated, base first, in [profile/runtime](profile/runtime/).

- **Bytes:** the parent gives every kind compile-time-parts' bytes and allocations (the keyed kind 1 031 against
  1 028, its build-to-build spread), and the base every kind the round's base gives.
- **Code size**, `.text`: lithia-bench's runner 2 076 887 (base) → 2 434 007 (parent, +17.2%); the layout stage's
  `hold` program 1 164 462 → 1 301 982 (+11.8%).
- **`node!`'s compile time**, ms a unit, base → parent, to build in release: source 1.46 → 1.70, derived
  10.77 → 10.60, derived-4 24.53 → 19.14, options 13.42 → 11.49, async 17.87 → 13.55, keyed 17.84 → 14.09, outputs
  23.58 → 21.47, fields 13.82 → 13.12, source-host 13.47 → 13.81. The base ran second and slower in most forms, on a
  machine other work shares; these do not show the 10-19% compile-time-parts measured against its own parent.
- **Runtime**, the median of three runs each: the parent is slower beyond both engines' spreads in protocol
  overhead (528 → 590 ns a node run, +11.7%, spreads 2% and 1%) and in spawn overhead (505 → 550 ns, +8.9%, spreads
  16% and 8%), and faster in creation and letting go (−10% to −13%) and wide creation (−7%); the geometric mean of
  every figure is 0.98.

## Hypothesis

Each `node!` form compiles one record per value type and key, `Node<Chroma, Inputs, Outputs, Body<K>, Keyed>`,
so code size and build time return to within 5-10% of the base, and each kind's record keeps no more bytes than in
parts-per-kind.

The record as designed: the header's core gains the runtime (`Option<Handle>`, 16), what a node created in a run
keeps (creator, lineage, holding generation: 40) and, in its spare bytes, the undecided flag and the fast path's
hint, and loses `kind` and `is_unit`, so its core goes from 216 to 272 bytes. Its tail holds the inputs (72), the
key (80), the write targets of a node with a body (16), an async source's block (24) and the scheduling lock, whose
state ends in the run state of a node with a body (120 without, 320 with). The body slot holds the value, the
comparator and the code (80; 56 without a body).

| record, with the `Arc`'s counts | parts-per-kind | compile-time-parts | predicted | glibc chunk | mimalloc class |
|---|---:|---:|---:|---:|---:|
| a plain source of a `u64` (a sub-graph's sources and its record too) | 464 | 408 | **464** | 480 | 512 |
| an async source block | 736 | 672 | **728** | 736 | 768 |
| a derived node, synchronous or async, writing or not (derived, effect, host-node, writer) | 784 | 728-744 | **776** | 784 | 896 |
| a keyed source created in a run | 464 + 48 + 80 | 552 | **544** | 560 | 640 |
| a derived node created in a run | 784 + 48 | 776 | **776** | 784 | 896 |

Each kind of the layout stage, bytes kept (allocations): source 552 (2), derived and rerun 1 120 (7), effect
1 136 (8), outputs 1 400 (11), fields 2 888 (15), keyed 1 020 ± 5 (5.1), created 1 344 (8), async 904 (3), writer
1 216 (9). Against parts-per-kind every kind is the same or smaller (source and fields the same, the rest 8 to 48
bytes smaller); against compile-time-parts every kind but the keyed one and the created one is larger, by the 16
bytes of a plain source's runtime and the 40 of the creation fields every node now has, less the 8 a synchronous
derived node's hint took.

- **Disproved** if any kind keeps more bytes or allocations than in parts-per-kind, if a record's allocation
  differs from the predicted figure without its cause found and named, or if lithia-bench's runner's `.text` or a
  form's release build is more than 10% above the base's.
- **Runtime** is held to the significance threshold: no row of lithia-bench slower than the base by more than 10%
  beyond what the same engine's repeats show.

Boxing what a node created in a run keeps would take its 40 bytes from every record (a plain source 424, a derived
node 736) at one allocation more for each node created in a run; that is named here as the candidate the bundle
asks for, and not built.
