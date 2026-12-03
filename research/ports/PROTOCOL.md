<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Ports research: procedure and index

The aim is the port fundamentals lithion's `cell!` and lita's `process!` build on: several outputs of
one node, each with its own change detection, that crates on top of lithia configure and its users
never see. [`survey/requirements.md`](survey/requirements.md) says what lithion and lita need,
[`survey/literature.md`](survey/literature.md) what others do, [`HYPOTHESES.md`](HYPOTHESES.md) the
candidates and their culling, and [`ADOPTION.md`](ADOPTION.md) what the adoption pull request must
carry.

This research follows [the scheduling research's protocol](../scheduling/PROTOCOL.md) (rounds,
stacked experiments, the correctness gate, measurement rules, verdicts) except where this file says
otherwise.

## Rounds, branches and folders

- **Round 1** starts from [`BASE`](BASE): this hub's first commit, the protocol, survey and harness
  on rc.2's engine as `research/scheduling/rc2` had it at `228591d`. rc.2 is not settled; a round 2
  starts on `nightly` once rc.2 and its open fixes are there.
- **The hub** is `research/ports/main`; **an experiment** is `research/ports/<name>`, created from
  `BASE`, or from its parent's engine commit when stacked. Only the folder `research/ports/<name>/`
  comes back to the hub (`git checkout research/ports/<name> -- research/ports/<name>`).
- **The harness is frozen on the hub**: `crates/compare/examples/ports.rs` and `ports_sweep.rs`, and
  `measure.py`. Their `ports` variant needs the round's port API (`Options::ports`, `Options::reads`
  and `node!`'s hidden `__layer` option) and builds only with the `ports` feature, which `measure.py`
  turns on where the engine has ports. Experiments never edit them.
- **TLA+**: experiments that touch scheduling extend `docs/tla` on their branch, on the combined
  spec of `research/scheduling/rc2-tla` (`dd83131`) for round 1.

```
research/ports/
  PROTOCOL.md          this file
  BASE                 the round's base commit
  HYPOTHESES.md        candidates and culling
  ADOPTION.md          what the adoption pull request must carry
  survey/              requirements and prior art
  measure.py           instructions per iteration: overhead, the 8x4 cell, the sweep
  experiments/         <name>.md per finished experiment, condensed; README.md indexes them
  <name>/README.md     while it runs: hypothesis, design, guarantees, results, conclusion
  <name>/change.diff   the change against BASE (or the parent) outside research/
  <name>/instructions/<host>.json
```

## Measuring

On two cores here, by instructions (callgrind), per the scheduling protocol's rules; ports add three
measurements, all in `measure.py`:

- `overhead`: the compare cases, this checkout against `BASE` (or `--against` a parent): what plain
  nodes pay.
- `variants`: a cell of 8 ports with 4 readers each, one port or all changed, as ports, projections
  and one plain value.
- `sweep`: per port of a node (P = 1 to 64, no readers; configurations an engine refuses, such as more
  ports than it allows, are skipped), per reader of an unchanged port, per changed
  port per write (K of 16 and of 64), and per creation.

Plain-node overhead counts as a difference only beyond ±0.5%, what a case moves between runs here.

## Index

| experiment | status | verdict | hypothesis |
|---|---|---|---|
| `baseline` | measured | — | the unchanged engine at `BASE` |
| [`parent-filter`](experiments/parent-filter.md) | done (attempt 1 of PH1, before the hub) | reject: +1.2–3% on plain nodes | PH1 with the filter in the parent's release |
| [`versions`](experiments/versions.md) | done (`1e37724`) | adopt | PH1: one value, a version per port, the filter on the child's side |
| [`reserved`](experiments/reserved.md) | done (stacked on `versions`, `de1e638`; TLA+ on `access`, `0850b22`) | adopt | PH4: status and failure as reserved ports |
| [`access`](experiments/access.md) | done (stacked on `reserved`, `0850b22`) | adopt, with `reserved` | PH7: lithion's access module, named for its surface's hash; ports as types |
