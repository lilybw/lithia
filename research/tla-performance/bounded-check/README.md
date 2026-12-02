<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# T10 `bounded-check`: a bounded run passes only if TLC ran to its bound

Branch `research/tla-performance/bounded-check` from BASE `0fdd4c0`. Entry T10 of `HYPOTHESES.md`;
evidence in `survey/profile.md` ("A bounded model that stops early passes").

## Hypothesis

On PR #7's extended run 46750940340, `MCDiamond`'s TLC ended after 119 of its 270 minutes with
4 770 513 states (13 866 999 in 270 minutes on 2026-11-29), and `tlc.py` printed `ok … no error
within 270 min`: a bounded model passes whenever TLC's output has no error line, however TLC ended.
The job log keeps only that summary line, so why TLC stopped cannot be told afterwards.

`tlc.py` can tell the three endings apart: its own timeout stopped TLC (the bound was reached), TLC
finished the search (`Model checking completed`, the depth line), or TLC exited on its own before
either. The third must fail, printing TLC's exit status and last lines, and what the machine had left
(memory, disk where TLC keeps its states), so the job log says why. No performance claim.

**Disproved if** a bounded run that reaches its bound, or finishes, fails under the new check (a false
alarm), or a forced early stop (TLC killed, or out of heap) still passes.

## Design

- `run` returns TLC's exit status and whether `tlc.py`'s timeout stopped it; `check` passes a bounded
  model only if the timeout stopped it with no error, or TLC finished the search with no error.
  Otherwise `FAIL … TLC stopped after N min, before its M-min bound, without finishing (exit status
  S)`, followed by TLC's last 40 lines and the free memory and disk at that moment.
- An unbounded or `MODEL/D` run that ends without its figures already fails; it gains the exit status
  in its message.
- Only `tlc.py` changes (its docstring says what a bounded pass means); `extended.yml` is outside
  this experiment's files, and its job log keeps what `tlc.py` prints, so the message carries it.
- Find from the run's job logs, if they allow, why `MCDiamond`'s TLC stopped.
- Test locally on a small model in a scratch clone: a short bound reached (passes), a run that
  finishes inside its bound (passes), TLC killed with SIGKILL mid-run as the kernel's OOM killer
  would (fails, exit status 137), and TLC given a tiny heap (fails).

## What it could stop checking

Nothing; it fails runs that passed without checking what they claimed.

## Results

**The test** (`test.sh`, output in `test-out.txt` and `test-oom.txt`): two scratch clones of
`docs/tla` and `.github/scripts/tlc.py`, one with this branch's `tlc.py`, one with BASE's, and
`counts.tsv` recording `MCCutChain` and `MCCutChild` as `bounded 1`; one worker, pinned jar, under
the CPU lock.

| Case | This branch | BASE |
| --- | --- | --- |
| A: `MCCutChain`, stopped at its 1-minute bound | `ok … no error within 1 min (2,011 distinct states)` | `ok` |
| B: `MCCutChild`, finishes in seconds | `ok       MCCutChild: 1 295 states, depth 49 (4 s), the whole search within its 1-min bound; --record makes it a counted model` (`test-finished.txt`; `--record-from` on it records `MCCutChild 1295 49`) | `ok … no error within 1 min` |
| C: `MCCutChain`'s Java killed with SIGKILL after 20 s, as the kernel's OOM killer would | `FAIL … TLC stopped before its 1-min bound without finishing (2,031 distinct states) (exit status 137; 20 s)`, the memory and disk left, TLC's start line and last 40 lines, which end with bash's `line 25: 21267 Killed java …` | `ok … no error within 1 min (1,576 distinct states)` |
| D: `-Xmx48m` | `ok … no error within 1 min (376 distinct states)`: TLC slowed down under GC but ran to the bound | `ok` |
| E: `-Xmx16m` | `FAIL … Error: Java ran out of memory` | the same `FAIL` |

So the new check fails exactly the case BASE passed wrongly (C), and changes no verdict where TLC
reached its bound or finished. Case E shows that an out-of-memory error inside Java is reported by
TLC with an `Error:` line, which `tlc.py` already failed on.

**Why `MCDiamond` stopped on run 46750940340** (job 143013728835): most likely because TLC
finished. The job log holds only `tlc.py`'s summary, `ok       MCDiamond: no error within 270 min
(4770513 distinct states)`, printed 118.7 minutes after the step started, and the run kept no TLC
log. But the next extended run, 46779316341 (job 143113736882, BASE's spec and `tlc.py`), ended
`MCDiamond` after 111 minutes with the same line and **exactly the same 4 770 513 distinct states**.
CI runs TLC with four workers, whose order differs from run to run; a TLC killed at some moment would
leave a different count each time (it is the last minute's progress line), while a complete search
leaves the same one. So `MCDiamond` at BASE is a finite model of 4 770 513 states that TLC explores,
`Terminates` included, in under two hours on a CI runner (13 866 999 states in 270 minutes on
2026-11-29 were an older spec's, before the cut-off's constants shrank it). The other bounded model,
`MCCutKeyed`, ran its full 270 minutes on 46779316341.

BASE's `tlc.py` could not tell a complete search from a stop: both printed `no error within 270
min`. Case E also rules out the alternative: an out-of-memory error inside Java prints `Error: Java
ran out of memory`, which `tlc.py` fails on. With this change a bounded model whose whole search
fits prints its figures in the format `--record-from` reads (`ok       MCDiamond: 4 770 513
states, depth D (…), the whole search within its 270-min bound; --record makes it a counted
model`), and a stop before the bound fails with the exit status, the memory and disk left and TLC's
last lines.

**Proposed for the main session:** run `MCDiamond` once more in CI with this `tlc.py`
(`extended.yml -f tlc=MCDiamond`); expected `ok       MCDiamond: 4 770 513 states, depth …`, in
under two hours on four workers. Then `tlc.py --record-from LOG` turns its row into a count
(`MCDiamond 4770513 DEPTH extended`), so a change that moves it shows up, and the README's sentence
that `MCDiamond` never finishes, and `extended.yml`'s comment, can go.

## Conclusion

**Adopt.** `tlc.py` now passes a bounded model only if its own timeout stopped TLC or TLC finished
the search, both without error; a TLC that exits early fails with its exit status, the resources
left and its last lines. A bounded model whose whole
search fits in its bound prints its figures, which `--record` or `--record-from` keep. Nothing it
passed rightly now fails. No performance effect. A run slowed
down by too small a heap (case D) still passes at its bound, with the states it reached in the
summary line, as before.

