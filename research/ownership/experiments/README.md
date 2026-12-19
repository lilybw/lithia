<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Ownership: experiments

One summary per experiment of the round, condensed from the folders that held each experiment's README,
diff and results: hypothesis, change, result, verdict and the maintainer's decision, with the commits they
cite. Both branched from BASE `af703d4`.

| experiment | hypothesis | verdict | result |
|---|---|---|---|
| [counted-model](counted-model.md) | option B keeps every lifetime property in `Lifetimes.tla` | B as designed disproved; B with helping and the cascade mark holds | a rise absorbed by another thread's crossing loses an effect (`MCReturnCounted`, 18 states); eager edges and the rise side close it without a lock |
| [counted-support](counted-support.md) | option B and inline drops in the engine, against BASE | adopt; threshold 3 met | `create` −69% instructions and 0.28× the time, `hub-drop` 0.50×; `mesh-create` +50%, 11% of falls start a trial |

The survey and the design were written on branches of their own and are kept whole: `research/ownership/lithia`
(tip `1727f03`) as [survey/lithia.md](../survey/lithia.md), `research/ownership/prior-art` (`4c6497d`) as
[survey/prior-art.md](../survey/prior-art.md), and `research/ownership/options` (`ee2a0c9`) as
[design/options.md](../design/options.md).

## Outcome

Counted support with local trial deletion, its repair (eager edges and the rise side), the cascade mark and
drops made inline reached `research-and-development` with the rc.3 optimization round, merged as `4242d12`,
and ship in 1.0.0-rc.3 ([ADOPTION.md](../ADOPTION.md)). Its threshold 3 was met: graphs with loops pay more
than the sweeps did. The open questions are in [the README](../README.md), each with where it now lives.

## Where the rest is

The experiment folders, `counted-model/` and `counted-support/` with its `change.diff` and the profiles
`cloud`, `cloud-inline`, `cloud-repaired`, `cloud-paths` and `cloud-compile`, are in the hub's history at
`c6b5521`.
