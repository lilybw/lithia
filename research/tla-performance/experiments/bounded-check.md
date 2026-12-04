<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# T10 `bounded-check`: a bounded run passes only if TLC ran to its bound

Branch `research/tla-performance/bounded-check` from BASE `0fdd4c0`; survey: profile ("A bounded model
that stops early passes").

**Hypothesis.** On PR #7's extended run 46750940340, `MCDiamond`'s TLC ended after 119 of 270 minutes
with 4 770 513 states and `tlc.py` printed `ok … no error within 270 min`: a bounded model passed
whenever TLC's output had no error line. `tlc.py` can tell its own timeout, a finished search and an
early exit apart, and fail the third. No performance claim. *Disproved if* a run that reaches its bound
or finishes fails (a false alarm), or a forced early stop still passes.

## Change

- `.github/scripts/tlc.py` only. `run` returns TLC's exit status and whether `tlc.py`'s timeout stopped
  it; `check` passes a bounded model only if the timeout stopped it, or TLC finished the search, both
  with no error. Otherwise `FAIL … TLC stopped before its M-min bound without finishing (exit status
  S)`, the free memory and disk, TLC's start line and last 40 lines.
- A bounded model whose whole search fits prints `ok MODEL: S states, depth D (…), the whole search
  within its M-min bound; --record makes it a counted model`, which `--record-from` reads.
- An unbounded or `MODEL/D` run that ends without its figures already failed; it gains the exit status.

## Evidence

Local test: two scratch clones (this `tlc.py`, BASE's), `counts.tsv` marking `MCCutChain` and
`MCCutChild` `bounded 1`; one worker, pinned jar.

| Case | Branch | BASE |
| --- | --- | --- |
| A: `MCCutChain` stopped at its 1-min bound | `ok`, 2,011 distinct states | `ok` |
| B: `MCCutChild` finishes | `ok`, 1 295 states, depth 49 (4 s), whole search | `ok … no error within 1 min` |
| C: Java SIGKILLed after 20 s (as the OOM killer would) | **FAIL**, 2,031 states, exit status 137; 20 s | `ok`, 1,576 states |
| D: `-Xmx48m` | `ok`, 376 states (slowed, ran to the bound) | `ok` |
| E: `-Xmx16m` | FAIL `Error: Java ran out of memory` | the same FAIL |

`MCDiamond`: run 46750940340 (job 143013728835) printed `ok … (4770513 distinct states)` 118.7 min into
the step; run 46779316341 (job 143113736882, BASE's spec) ended it after 111 min with exactly 4 770 513
states. Four workers stopped at a random moment leave different counts, so the search finished.
`MCCutKeyed` ran its full 270 min there. The 13 866 999 states of 2026-11-29 were an older spec's.

After the write-up (ADOPTION.md): `MCDiamond`'s whole search, 4 770 513 states, depth 71, in 211 min,
reported as finished (run 46987119308); 6 min in the combination.

## Verdict

**Adopt.** Fails exactly the case BASE passed wrongly (C); no verdict changes where TLC reached its
bound or finished; no performance effect.

## Pitfalls

- A run slowed by too small a heap (D) still passes at its bound, with the states it reached.
- An out-of-memory error inside Java is TLC's `Error:` line (E), which `tlc.py` already fails on; the
  new check is for a TLC killed from outside (exit 137) or exiting on its own.
- A bounded model that finishes is a counted model: record it with `--record-from LOG`, so a change
  that moves it shows up.
- To retest: clones with a model marked `bounded 1` in `counts.tsv`, and the `tlc2.TLC` java whose
  working directory is the clone's `docs/tla/models` killed with SIGKILL mid-run (`test.sh` in the
  full folder).

Full folder: research/tla-performance/bounded-check/ at 691afd7
