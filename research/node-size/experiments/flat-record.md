<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# flat-record: the node record without nesting, and the ways to reach what every node shares

The fifth experiment of the node-size round, on `rc4/research/node-size/flat-record`, from `1ee8f99`, whose engine is
`57244f3`'s. The maintainer's direction of 2026-12-25: `node!`'s five parts and the state every node shares are fields
directly on `Node<Chroma, Inputs, Outputs, Body, Keyed>`, what nodes share as one plain struct per domain of
responsibility. The record before it is an alias, `HeaderRecord<HeaderParts<…>>`, nested so that an erased reference
reads the shared fields in place.

## Hypotheses

Written before anything was built, from the counts of `57244f3` and the engines before it: an indirect call costs about
10 instructions, a node run on the protocol row about 6 000, and 17.1 indirect calls are left in it, none of them for a
shared field.

| form | node run (protocol, spawn, framing) | write (clock) | read, clone, drop (handles) | creation | bytes a node | `.text` |
|---|---|---|---|---|---|---|
| (a) flat, shared fields read in place | ±1% | ±1% | ±1% | ±1% | +0 to +16: a domain's loose bytes no longer fill another's padding | ±1% |
| (b) flat, one accessor call a domain | +5 to +8%: 24.9 `header()` calls a run before the header came first, and more now that a function reading two domains calls twice | +4 to +8% | +3 to +6% | +1 to +2% | as (a) | ±1% |
| (c) flat, one accessor call for all domains | +4 to +6% | +3 to +6% | +3 to +6% | +1% | as (a) | ±1% |
| (a) with a typed handle's value in place | 0 to −0.5% | −1% | −3 to −4%: one call a read | 0 | as (a) | −0.1% |
| (i) inlining hints on the hot path | −1 to −2% | −1% | 0 | 0 | 0 | +1% |
| (ii) a run path compiled per shape | −2 to −4%: about 10 of the 17 calls, and the branches on their answers | −1% | 0 | 0 | 0 | +5 to +10% in lithia |
| (iii) a run path compiled per node type | −5 to −8% | −3% | 0 | 0 | 0 | more than 10%, and in the user's crate |
