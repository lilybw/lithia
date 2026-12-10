<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Node size

How small can a node be? A round of the [optimization protocol](../OPTIMIZATION_PROTOCOL.md), on the hub
`research/node-size/main`.

**Status:** set up; the survey (step 1) has not started.

## Why

On rc.3's adoption branch a node's record is 1 024 bytes on 64-bit targets: subnode-readers' wider
subscriber entries and lock-free-reads' value cell took it past the 1 000 bytes record-size's test held it
to (glibc serves 1 024 bytes and up as large requests). That test is ignored until this round answers.

## The round

- **Goal variable:** bytes per node, to be defined in step 1: the record's allocation alone, or every
  allocation a node keeps while it lives, by kind of node.
- **Project boundaries and guard variables:** lithia's, in the protocol's [In lithia](../OPTIMIZATION_PROTOCOL.md#in-lithia);
  this round adds its own in [PROTOCOL.md](PROTOCOL.md).
- **Base:** the commit `research-and-development` holds once rc.3's adoption is merged, written to `BASE`
  then.

## Layout

| path | holds |
|---|---|
| `BASE` | the round's base commit (not yet set) |
| [PROTOCOL.md](PROTOCOL.md) | this round's instrument, decision rule and index of experiments |
| `survey/` | step 1: where a node's bytes go, by field and by kind of node |
| `design/` | step 2: how other engines and allocators keep such records small, with sources |
| [HYPOTHESES.md](HYPOTHESES.md) | step 3 and the cull of step 4 |
| [ADOPTION.md](ADOPTION.md) | steps 7 and 8: verdicts and the maintainer's decisions |
| `experiments/` | step 11: a summary of each experiment |
