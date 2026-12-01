<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# parent-filter

PH1's first attempt, before this hub: branch `research/ports/parent-filter` (`4571c84`), on
`research/scheduling/rc2` at `fa569be`, not on `BASE`. Kept for the record; `versions` carries the
later attempts.

## Design

As [`versions`](../versions/README.md), but the parent's release carried its port versions: `Release`
and `Carry` gained an `Option<Arc<PortVersions>>`, and `release_children` filtered each child with the
mask it read of that parent.

## Results

Instructions per iteration under callgrind against `fa569be`, one run each (the JSON was overwritten
by later runs; the figures are from the session's log):

| case | `4571c84` | with a `ported` flag in `Release`, reads built only when given (not committed) |
| --- | --: | --: |
| deep | +2.47% | +1.20% |
| broad | +2.05% | +1.19% |
| diamonds | +2.91% | +1.95% |
| tree | +2.93% | +1.21% |
| avoidable | +0.33% | +0.07% |
| create | +2.49% | +0.15% |

Profiled: a larger `Release` moved through the work queue, an `Arc` clone and drop per release, a
dynamic call to read the parent's header in the drain, and an allocation per creation for the reads.

## Conclusion

**Reject.** Filtering where the child already is, with the parent's versions held by the child,
leaves every release of a plain parent as it was; see `versions`.
