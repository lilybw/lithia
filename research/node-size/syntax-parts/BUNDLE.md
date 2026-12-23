<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->
# syntax-parts: the record's parameters are the parts `node!` writes

## The maintainer's direction (2026-12-23, 2026-12-24)

compile-time-parts met its byte targets but made every `node!` form compile in four variants, one per
combination of the parts decided at creation, and a derived form's release build took 10-19% longer.
The record is rebuilt around what the syntax decides, and everything else becomes a field.

- **The record:** `Node<Chroma, Inputs, Outputs, Body<K>, Keyed>`, each parameter a part of `node!`'s syntax:
  the inputs (`|a, b|`), the named outputs, the body and its value type, its chroma (`Sync` or `Async`; the
  word is new on purpose, so no one reads an assumption into it) and `.keyed(…)`. Source, derived, effect and
  host are not kinds the engine stores: they follow from which parts are present. Inputs make a node derived;
  a node with no body is a plain source; an async body without inputs is an async source; `K = ()` is an
  effect; outputs make a host.
- **`Body<K>` and `NoBody<K>`:** the value type is read off the body slot, with the comparator. A plain source
  has a value and a comparator but no code.
- **Fields every node has, not parameters:** the runtime, `Option<Handle>` (empty for a plain source whose
  values never drop off the protocol, which keeps off the handle's shared count, and under loom);
  `last_run_was_slow`, in the header's spare bytes; `writers`, as now; what a node created in a run keeps
  (creator, lineage, holding generation, the undecided flag), inline for now and named in the write-up as a
  candidate for boxing, with what boxing would save and cost.
- **Fields whose types follow the parameters:** the run state follows the body (a node without a body has
  none, with no bytes); the write targets follow the body; an async source's run id and the lease of its
  block's `move` captures follow `Chroma` and `Inputs` together, so only async sources carry them.
- **No stored kind:** `Kind` and `is_unit` go. What a node is, is a constant of its record's type, asked
  through the vtable the engine already calls.
- **No per-kind aliases** such as `AsyncDerivedNode`: the declaration reads plainly. An alias stays only
  where it is warranted, named in the write-up with why.
- **Left as it is:** the boxed sub-node record (what a node reads of its parents' sub-nodes, and a host's
  outputs). sub-nodes-as-parents replaces it.
- **`yield` is gone** from lithia before this starts: the body has no generator shapes, and the run state
  splits by chroma (a sync run keeps none of an async run's states).

The priority is a clear and concise internal node architecture:

- **Concise:** take a hard look at what is required, strip what was assumed, and reduce the internals to
  that. Nothing from parts-per-kind or compile-time-parts stays because it exists; each piece stays only
  where the new record needs it.
- **Consistent:** internal names and structure mirror the public API and `node!`'s syntax, so it is plain
  which part comes from where. That makes errors easier to reason about and hot paths easier to find.
- **Functional over object-oriented:** concerns kept apart, code segmented by domain of responsibility, not
  by class-like wrappers.
- **Simplicity before optimization:** an optimization that complicates the structure may go, named in the
  write-up, for a later pass.

## Hypothesis (to be fixed at step 6.2, after the parent is measured)

Each `node!` form compiles once, so build time and code size return to within 5-10% of the base. Bytes per
record follow from compile-time-parts' figures: a plain source about 408 + 16 (runtime) + 48 (creation in a
run) bytes, a derived node about 728 + 16 (write targets) + 48. A plain source may sit a few bytes over
parts-per-kind's 464; the write-up says by how much and what boxing the creation data would give.
Allocations per kind are no higher than compile-time-parts'. Fix the exact predictions before building.

## Bars

- **Hard guards:** the round's (PROTOCOL.md, Project boundaries): behaviour, the public API, the validation
  cases, the compile-error tests, `access.py --check`, nothing leaks.
- **Significance (2026-12-23):** runtime, build time and code size each within 5-10% of the base, measured as
  PROTOCOL.md's decision rule says.
- **Bytes and allocations:** per kind, no worse than parts-per-kind (records 464, 736, 784), or each excess
  named with its cause. The record-size test stays on at 1 040 bytes for every shape.
- **Disabled:** nothing, unless named.

## Procedure

1. Branch from compile-time-parts' head and merge the base that drops `yield`; measure that merge as the
   parent (layout, allocations, build time, code size, lithia-bench three times alternated with the base).
2. Fix the predictions in the write-up, then build in steps that each compile, pass `check.py` and are
   measured: the parameters and the body slot; the fields that follow parameters; the fields every node
   has; removing `Kind`, `is_unit` and the aliases; whatever the new record no longer needs.
3. Run `check.py full` (loom both ways) at the end; TLC and Miri belong to adoption.

## The write-up

`research/node-size/syntax-parts/README.md`: what was built; each parameter and field with what it holds
and why it is there; what was removed and why it was not required; the measurements against the parent,
the base, parts-per-kind and compile-time-parts; every bar; and the questions left for the maintainer.
