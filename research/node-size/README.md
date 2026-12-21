<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Node size

How small can a node be? A round of the [optimization protocol](../OPTIMIZATION_PROTOCOL.md) for rc.4,
on the hub `rc4/research/node-size/main`.

**Status:** steps 1 to 4 done: the base surveyed ([survey](survey/README.md)), put in perspective
([design](design/README.md)), the hypotheses written and culled ([HYPOTHESES](HYPOTHESES.md)). The cull
waits for the maintainer's approval; no experiment has started.

## Why

A node's record is 1 024 bytes on 64-bit targets, 1 040 with its `Arc`'s counts, and 1 048 with the
`test-util` feature. That is past the largest request glibc keeps in its per-thread cache (1 032 bytes),
and inside mimalloc's 1 025-1 280-byte class, which rounds it up by 240 bytes. The
record-size test, which held the record to 1 000 bytes, has been ignored since rc.3's adoption took the
record past it, until this round answers. The record is also most of what each node touches when it is
made and freed: on many cores, creating nodes costs several times what it costs on one, and whether that
is the memory each node touches is still to be measured (spec §15).

## The round

- **Goal variable:** the bytes a node keeps allocated while it lives, by kind of node, fewer is better: the
  six kinds of the profiling suite's layout stage (a source, a derived node run once, one run again, an
  effect held by support, a host-node with two outputs, a sub-graph of three fields). The record's
  allocation leads among them, read with the size class it falls in (glibc's per-thread cache, mimalloc's
  classes; [PROTOCOL](PROTOCOL.md)). A handle's size is reported beside them: a body's captures hold
  handles, so it reaches each node's heap.
- **Project boundaries and guard variables:** lithia's, in the protocol's [In lithia](../OPTIMIZATION_PROTOCOL.md#in-lithia),
  with this round's in [PROTOCOL.md](PROTOCOL.md).
- **Base:** `2571147`, `research-and-development` on 2026-12-21 (`BASE`), merged into the hub at
  `6a232b3`; the hub's engine is the base's, and only `research/` differs.

### Why the base moved from 4242d12

The hub was set up on rc.3's adoption, `4242d12`, before the survey began. By 2026-12-21
`research-and-development` was 596 commits past it, and nearly every part of the record had changed: each
node keeps a stamp record from its creation on (spec §7.6), the told protocol added its state to that
record and the header, the engine moved under `engine/` and the API under `api/`, and the profiling suite
gained the layout stage this round measures with. A survey of `4242d12` would describe a record that no
longer exists, and every experiment would have to be ported to the current engine to be adopted. The
round therefore starts again from `2571147`, which nothing has measured yet, and `4242d12`'s figures stay
in `docs/BENCHMARKS.md` for comparison.

A pass that only renames types (`Lifetime` to `Sustainers`, `Shape` to `Policies`, `Code` to
`BodyAndComparator`, among others) may reach `research-and-development` before step 5. Experiments start
from whichever head is current then: if it differs from `2571147` by renames alone, `BASE` moves to it,
the layout stage is run on it once to show that every size is the same, and the change and that run are
recorded here; if it changes any size, the survey is taken again first.

## Layout

| path | holds |
|---|---|
| `BASE` | the round's base commit |
| [PROTOCOL.md](PROTOCOL.md) | this round's instrument, decision rule and index of experiments |
| [survey/](survey/README.md) | step 1: where a node's bytes go, by field and by kind of node; `profile/` holds the suite's reports |
| [design/](design/README.md) | step 2: how allocators, other engines and the literature meet the same patterns, with sources |
| [HYPOTHESES.md](HYPOTHESES.md) | step 3 and the cull of step 4 |
| [ADOPTION.md](ADOPTION.md) | steps 7 and 8: verdicts and the maintainer's decisions |
| `experiments/` | step 11: a summary of each experiment |
