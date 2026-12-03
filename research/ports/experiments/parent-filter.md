<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# PH1 `parent-filter`: the filter in the parent's release

Branch `research/ports/parent-filter` (`4571c84`), on `research/scheduling/rc2` at `fa569be`, not on BASE:
PH1's first attempt, before the hub. [`versions`](versions.md) carries the later attempts.

**Hypothesis.** PH1 (one value, a version per port; a child reading some ports of a parent takes from
each release only their change) with the filter where the release is made. No hypothesis of its own was
pre-registered; it was judged by what plain nodes pay.

## Change

As `versions`, but the parent's release carried its port versions: `Release` and `Carry` gained an
`Option<Arc<PortVersions>>`, and `release_children` filtered each child with the mask it read of that
parent.

## Evidence

Instructions per iteration under callgrind against `fa569be`, one run each; the JSON was overwritten by
later runs, so the figures are from the session's log.

| case | `4571c84` | with a `ported` flag in `Release`, reads built only when given (not committed) |
| --- | --: | --: |
| deep | +2.47% | +1.20% |
| broad | +2.05% | +1.19% |
| diamonds | +2.91% | +1.95% |
| tree | +2.93% | +1.21% |
| avoidable | +0.33% | +0.07% |
| create | +2.49% | +0.15% |

Profiled: a larger `Release` moved through the work queue, an `Arc` clone and drop per release, a dynamic
call to read the parent's header in the drain, and an allocation per creation for the reads.

## Verdict

**Reject** (+1.2–3% on plain nodes). Filtering where the child already is, with the parent's versions
held by the child, leaves every release of a plain parent as it was: `versions`.

## Pitfalls

- Anything a release carries for ports is paid by every plain parent's release: size of `Release`, an
  `Arc` per release, a dynamic call in the drain. Even with a `ported` flag it stayed beyond ±0.5%.
- The figures are single runs against `fa569be`, before rc.2 gained the comparator on a clone and the
  wave pruning (`228591d`, BASE's engine), so they are not on `versions`' footing.

Full folder: research/ports/parent-filter/ at c1dd3ec
