<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Node size

How small can a node be? A round of the [optimization protocol](../OPTIMIZATION_PROTOCOL.md) for rc.4,
on the hub `rc4/research/node-size/main`.

**Status:** steps 1 to 4 done; the maintainer decided the cull on 2026-12-21 (below), and step 5's bundle
for the first experiment, [parts-per-kind](parts-per-kind/README.md), is written. No experiment has started.

## Why

A node's record is 1 024 bytes on 64-bit targets, 1 040 with its `Arc`'s counts, and 1 048 with the
`test-util` feature. That is past the largest request glibc keeps in its per-thread cache (1 032 bytes),
and inside mimalloc's 1 025-1 280-byte class, which rounds it up by 240 bytes. The
record-size test, which held the record to 1 000 bytes, has been ignored since rc.3's adoption took the
record past it, until this round answers. The record is also most of what each node touches when it is
made and freed.

## The round

- **Goal variable:** the structure of the node record and the bytes each kind of node keeps allocated while
  it lives, fewer is better: the ten kinds of the profiling suite's layout stage (a source, a derived node run
  once, one run again, an effect held by support, a host-node with two outputs, a sub-graph of three fields,
  a keyed source and a derived node created in a run, a finished async source block, an effect that writes a
  source). The record's allocation leads among them, read with the size class it falls in (glibc's
  per-thread cache, mimalloc's classes; [PROTOCOL](PROTOCOL.md)). This is not a performance round:
  performance gains, if any, are incidental.[^cores]
- **Project boundaries and guard variables:** lithia's, in the protocol's [In lithia](../OPTIMIZATION_PROTOCOL.md#in-lithia),
  with this round's in [PROTOCOL.md](PROTOCOL.md).
- **Base:** `d9373ff` (`BASE`), `research-and-development` once the rename pass was merged, which is merged
  into the hub at `9765133`. Its layout stage ([survey/profile/cloud-renamed](survey/profile/cloud-renamed/report.md))
  gives every type the size and every kind the bytes, allocations and sites they had on `2571147`, the survey's
  base; the stamp record's fields differ only by name.

## The maintainer's decisions (2026-12-21)

- **Timing:** the round waits for the rename pass, merged as `d9373ff`. It renamed types only (`Lifetime` to
  `Sustainers`, `Shape` to `Policies`, `Code` to `BodyAndComparator`, the told protocol to flicker
  suppression): comparing the engine's, the macro's and the parser's code token by token, without comments
  and strings, 87 identifiers were renamed one to one, and nothing else changed but imports, module names
  and rustfmt's punctuation, so no size can have moved. The layout stage on it confirmed that every kind
  keeps the same bytes and every type the same size as on `2571147`, and `BASE` moved there.
- **Goal:** the structure and the bytes each kind of node keeps; performance is incidental, and many-core
  effects are not a priority.
- **One role per field:** each field of the record has one role. Hypothesis 1, which had the run slot and
  the handover share a field, is dropped for that reason.
- **First, a record per kind:** different headers for different kinds of node, built as a record composed
  at compile time of the parts each kind needs, absent parts excluded. This restructuring comes first,
  since everything else builds on it; hypotheses 2 and 6 follow on top of it if they still apply
  ([HYPOTHESES](HYPOTHESES.md#maintainers-decisions-2026-12-21)).
- **Tests and models may be rewritten:** the restructuring may need any amount of loom models, TLA+ models,
  unit and edge tests, kept mutations and internal tooling rewritten, and that counts against no design.
  The hard guards are behaviour and the public API: the validation cases, the spec's stated behaviour and
  the public API surface.

### Why the base moved from 4242d12, then to d9373ff

The hub was set up on rc.3's adoption, `4242d12`, before the survey began. By 2026-12-21
`research-and-development` was 596 commits past it, and nearly every part of the record had changed: each
node keeps a stamp record from its creation on (spec §7.6), the told protocol added its state to that
record and the header, the engine moved under `engine/` and the API under `api/`, and the profiling suite
gained the layout stage this round measures with. A survey of `4242d12` would describe a record that no
longer exists, and every experiment would have to be ported to the current engine to be adopted. The
round therefore starts again from `2571147`, which nothing has measured yet, and `4242d12`'s figures stay
in `docs/BENCHMARKS.md` for comparison.

The rename pass then reached `research-and-development` before step 5, as expected (above).

## Layout

| path | holds |
|---|---|
| `BASE` | the round's base commit |
| [PROTOCOL.md](PROTOCOL.md) | this round's instrument, decision rule and index of experiments |
| [survey/](survey/README.md) | step 1: where a node's bytes go, by field and by kind of node; `profile/` holds the suite's reports |
| [design/](design/README.md) | step 2: how allocators, other engines and the literature meet the same patterns, with sources |
| [HYPOTHESES.md](HYPOTHESES.md) | step 3 and the cull of step 4 |
| [parts-per-kind/](parts-per-kind/README.md) | step 5: the bundle of the first experiment |
| [ADOPTION.md](ADOPTION.md) | steps 7 and 8: verdicts and the maintainer's decisions |
| `experiments/` | step 11: a summary of each experiment |

[^cores]: Whether the memory each creation touches is what creations on many cores wait for (spec §15) would
    need a 16-core machine; it is not a priority of this round.
