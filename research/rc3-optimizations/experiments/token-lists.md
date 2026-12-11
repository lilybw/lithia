<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O21 `token-lists`: token lists that never spill to the heap

Branch `research/rc3-optimizations/token-lists` (tip `7015899`, engine `b7eb48a`) from BASE `8ecc78c`.
Measured on `cloud`, the 2-vCPU KVM guest (glibc's allocator).

**Hypothesis.** The fast path gathers the tokens its runs close in one `SmallVec` of two entries per task
poll; `Tokens::append` concatenated, so a run closing a token of the epoch the last entry held added an
entry of its own, and the list spilled and doubled on the heap: 50.7 of `broad`'s 85.4 allocations a write,
8.6 of `deep`'s 16.3. Merging an appended entry into one of the same epoch keeps a step's list at one or two
entries: `broad` 85 → about 35, `deep` 16 → about 8. *Disproved if* `broad`'s allocations fall by less
than 40%.

## Change

- `graph/epoch.rs`: `Held::append` adds each appended entry's count to an entry of the same epoch among
  the list's last four, or pushes it. The list still closes one step per epoch, in id order.
- A unit test, `appended_tokens_of_one_epoch_share_an_entry`.

## Result

Gate: `check.py full` (352 tests, 69 loom models). TLC not run: the spec already closes tokens as counts
per epoch, and when the engine closes them is unchanged.

| case | allocations a write | instructions | time at one CPU |
|---|---|---:|---:|
| **broad** | **85.5 → 34.8** | −1.4% | 0.98 ≈ |
| **deep** | **16.3 → 7.8** | −1.7% | 0.99 ≈ |
| diamonds | 28.6 → 24.2 | −2.2% | 0.98 ≈ |
| tree | 12.1 → 10.1 | −2.9% | 0.97 ≈ |
| store-all | 27 → 21 | −1.1% | 0.99 ≈ |
| avoidable | 7 → 7 | +0.8% | 0.99 ≈ |

- `broad`'s allocator instructions 31 096 → 10 686 a write. Every case with more than one run per write is
  1–3% faster by the median, within noise; at two CPUs `broad` allocates 318.2 → 187.4.
- A write with one run pays the scan: `avoidable` +81 instructions (`Tokens::append` 86 → 114).

## Verdict

**Adopt**: −59% of `broad`'s allocations against a 40% bound, −52% of `deep`'s, for about 80 instructions
on a single-run write.

**Decided**: adopt. In `research-and-development` through merge `4242d12` (`896b501`), 1.0.0-rc.3.

Full folder: `research/rc3-optimizations/token-lists/` at `617fe7a`.
