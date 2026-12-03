<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# T7: TLC and JVM options

BASE 0fdd4c0. Entry T7 of [`HYPOTHESES.md`](../HYPOTHESES.md); survey L15 and the literature's notes,
`survey/profile.md` ("The jar", "TLC and JVM options").

## Hypothesis

Three questions, none of which changes a model:

1. **A pinned jar.** `tlc.sh` fetches the rolling `v1.8.0` release, which changed between 2026-11-28
   and 2026-12-01, so two CI runs a week apart may run different TLCs and a count can move with no
   change in lithia. A fixed build, fetched from a URL that keeps serving it and checked by sha256
   (failing loudly on a mismatch), makes every run reproducible. *Disproved if* no URL serves a fixed
   build of the v1.8.0 line and no other way to pin is practical.
2. **One worker for temporal checks.** TLC's maintainers reported a soundness bug in temporal
   checking with several workers (2024). Either the pinned build carries its fix, and CI keeps
   `-workers auto` for full models, or `tlc.py` runs every `.cfg` with `PROPERTIES` on one worker,
   at a cost that CI timings state (after T1, roughly BASE's four-worker times: MCReflow 21 min,
   MCSharedTarget 40, MCWhole 48). *Disproved if* the fix cannot be found in the build.
3. **Cheaper runs.** The profile found nothing in `tlc.sh`'s flags worth changing for a long run's
   speed. What is left is fixed cost: JVM start-up, class loading and parsing (about 2.5 s of each of
   the quick tier's 63 rows, roughly 2.5 of its 40 one-worker minutes at BASE and a larger share
   after T3 and T6), the trace spec TLC writes after every violation (each of `tla_mutations.py`'s
   catches), and checkpoints every 30 minutes (only the longest CI runs). Expected: class-data
   sharing (AppCDS) saves **0.3 to 0.8 s per run** (10 to 25 % of a small quick row);
   `-noGenerateSpecTE` saves a measurable fraction of a second per catch; `-checkpoint 0` saves
   seconds per hour-long run. *Disproved if* start-up on small models moves by less than the noise of
   five interleaved repeats.

## Design

- Pin: find what tlaplus publishes per build (release assets, CalVer git tags, Maven Central, the
  nightly site), choose a build, and make `tlc.sh` download it, check its sha256 and fail otherwise;
  `tla_mutations.py` uses the same jar.
- Workers: find the 2024 issue and its fixing commit in tlaplus' history, and whether later liveness
  fixes went into the pinned build; propose `tlc.py`'s rule and ask CI for the timings that price it.
- Start-up: time small models (quick-tier rows of both specs) with `tlc.sh`'s flags against each
  candidate (dynamic AppCDS archive, `-XX:TieredStopAtLevel` variants, serial GC for small runs,
  `-Xshare`, `-XX:-UsePerfData`), five interleaved repeats each, under the CPU lock, one worker;
  time one `tla_mutations.py` catch with and without `-noGenerateSpecTE`. Several models in one JVM
  only if TLC can be run twice in a process.
- Gate: the quick tier (or a stated sample of it) with `--jobs 1` under the lock with the changed
  scripts; every row `ok`. None of the options changes what TLC explores or checks, so the counts and
  the properties each `.cfg` names are the gate; `tla_mutations.py` on a sample shows catches are
  still read.

## What it could stop checking

Nothing, if the options only change the JVM and what TLC writes after a violation. Risks: a pinned
build that lacks a later TLC fix (a soundness bug fixed upstream after the pin would stay with us
until the pin moves), and a class-data archive built from another jar (the JVM checks the classpath
and refuses a mismatched archive, falling back to normal loading).

## Results

Local runs on two shared cores, one worker, under the CPU lock, 2026-12-03. Outputs in
[`gate/`](gate) and [`probes/`](probes).

### 1. A pinned jar

What tlaplus publishes per build (its `.github/workflows/main.yml` at `faafd17`, read from a clone):

- **GitHub releases.** Each build of master deletes and re-uploads `tla2tools.jar` on the `v1.8.0`
  release ("The Clarke release") and uploads it with `--clobber` to the `rolling` release. Both served
  sha256 `71c10e61…aae7` on 2026-12-03. The fixed releases (`v1.7.4` and older) are too old (v1.7.4
  takes hours over `Lifetimes.tla`).
- **CalVer git tags.** Each build tags its commit with its CalVer (`2026.11.28.004411` → `40a7882`,
  `2026.12.01.164731` and `2026.12.01.201816` → `faafd17`), but no release goes with a tag:
  `releases/download/2026.11.28.004411/tla2tools.jar` and `…/2026.12.01.201816/…` answer 404.
- **Maven Central.** Only `org.lamport:tla2tools:1.8.0-SNAPSHOT`, deployed to
  `central.sonatype.com/repository/maven-snapshots/` (`ossrh.xml.README`: "so far we have only pushed
  snapshots"). Snapshots are not kept for good, and that jar has `javax/` and `com/` stripped
  (`mailapi` becomes a dependency). Not reachable from this machine (proxy), not checked further.
- **nightly.tlapl.us/dist.** `rsync --delete` of the latest jar: rolling too.
- Kuppe on the tlaplus group ("Historical tla2tools.jar rolling builds"): "We don't archive those
  builds currently."

So **no public URL serves one build of the v1.8.0 line for good.** The practical pin is a mirror: the
jar as an asset of a release of this repository (public), which the maintainer creates once
(`gh release create tla2tools-2026.12.01.201816 tla2tools.jar --prerelease`, the jar being
`target/tla2tools-2026.12.01.201816.jar` after any `tlc.sh` run on this branch). `tlc.sh`
now tries the mirror, then tlaplus' `v1.8.0`, accepts only the pinned sha256, keeps the jar as
`target/tla2tools-2026.12.01.201816.jar` (so a stale `target/tla2tools.jar` is never reused), checks
it on every run (about 15 ms) and fails with what to do on any mismatch. Until the mirror exists,
`v1.8.0` still serves the pinned build; when tlaplus next builds master, a run without the mirror
stops with `no URL serves TLC 2026.12.01.201816; upload it to the release …` instead of running a
new TLC silently. A jar named in `TLA_TOOLS` runs with a warning (stderr, so in `tlc.py`'s log) when it
is another build: measuring scripts name theirs and record its checksum. `tla_mutations.py` asks
`tlc.sh --jar` for the jar, so both run the same one.

**Which build:** TLC `2026.12.01.201816` (git `faafd17`, sha256
`71c10e61d3ffe3b55549a9915142f5e2da106449d83119ee5418524ac719aae7`), not the round's
`2026.11.28.004411` (`40a7882`, `df7cef5d…2469`):
- the only commit between them is `faafd17` itself, "Report distributed TLC results in the server
  exit status (#1517)", which lithia does not use;
- it is what every CI run since 2026-12-01 ran (the T1, T3, T5, T6 gates), what the literature survey
  read, and the one build a URL still serves today, so CI on this branch works before the mirror
  exists;
- both carry the liveness fixes below (`bfe0877` is in both; it is not in the 2026-11-19 build
  `bc1b506`, which `/home/claude/lithia/target` and `/home/claude/tla-profile/target` still hold).

The quick tier with the pinned build and the new flags: **62 of 62 rows `ok`** (same distinct states and
depth as `counts.tsv`; [`gate/gate-quick-sample.txt`](gate/gate-quick-sample.txt),
[`gate/gate-quick-rest.txt`](gate/gate-quick-rest.txt); 1 184 s of TLC in all). The fetch:
0.7 s from `v1.8.0` (mirror 404); with a wrong checksum it fails after three rounds (7.7 s).

### 2. One worker for temporal checks

The 2024 report is tlaplus issue #971, "Multithreaded liveness checking gives inconsistent results"
(reproduced in `75c8b8b`, 2024-06-19). It is fixed by `c61bad9` (2024-07-25), "Do not override an fp's
done state when recording a new <<fp, tidx>> GraphNode": inserting a behaviour-graph node removed its
state from the liveness checker's seen set, which other workers' out-of-order insertions made
reachable ("This bug was unlikely to occur because state graph nodes are typically explored in BFS
order"). `c61bad9` is an ancestor of both builds above. Two more, both in the pinned build:
- #990 (`9b7d347`, 2024-07-10): tests with leads-to that leave behaviour-graph nodes undone under a
  forced thread schedule; TLC still reports the counterexample, only an assertion fails.
- #1523, fixed by `bfe0877` (2026-11-27), "Prevent missed liveness violations during SCC scans": a
  resize of the tableau node table during an SCC scan could move an accepting entry past the scan's
  limit and **report success**. Not specific to several workers; it is in `40a7882` and `faafd17`,
  not in `bc1b506` (2026-11-19).

Still open at `faafd17` (`@Ignore`d tests `Github1515*Test`): #1515, TLC ignores a pending `EXCEPT` on a
lazy function (`[[i \in S |-> e] EXCEPT …]`, or a variable's such value under a `VIEW`) applied in
`Init`, `Next`, `ENABLED` or a temporal formula. Neither spec has a function constructor under
`EXCEPT` or a `VIEW` (grep), and the issue does not depend on workers.

**Proposal:** `tlc.py` keeps `-workers auto` for full models, `/D` rows stay on one worker as now,
and `tlc.sh`'s pin comment says that a pin older than `c61bad9` must run every `.cfg` with
`PROPERTIES` on one worker. Forcing one worker would protect against no known bug of the pinned build.
Its cost after T1 is not measured yet: T1's CI runs on one worker took MCReflow 21 min,
MCSharedTarget 40, MCWhole 48, about BASE's four-worker times with fairness; on four workers with T1,
breadth-first search scales (survey L15; locally 1.7–1.9× on two cores), so one worker most likely
costs a factor of 2 to 3 on those three, 60 to 70 minutes of CI time per pull request. CI timing
asked for below.

### 3. Cheaper runs

- **Start-up is small.** A run reaches TLC's `Starting...` 0.4–0.6 s after `java` starts (parsing and
  semantic processing included; [`probes/spec-te.txt`](probes/spec-te.txt)); the rest of a 2.2 s
  `MCDefer` is checking, much of it in the interpreter before the JIT warms up. Across the quick
  tier's 62 rows that is about 35 s, 3 % of its 20 one-worker minutes on the pinned build.
- **Class-data sharing (dynamic AppCDS):** a 9.9 MB archive; medians 2.27 → 2.22 s (`MCDefer`), 2.43 →
  2.32 (`MCReflowBack`), 2.85 → 2.82 (`MCFastRise`), 6.42 → 6.72 (`MCSkip`), every range overlapping
  ([`probes/startup.json`](probes/startup.json), five interleaved repeats). Within noise: **rejected.**
- **`-XX:-UsePerfData`:** within noise. **Rejected.**
- **Serial GC:** 2.27 → 2.17, 2.43 → 2.31, 2.85 → 2.64, 6.42 → 6.01 s on the small runs (3–7 %,
  every range overlapping), but 6 % slower on `MCCutChain` (27 s; profile) and a single
  flag serves both. **Kept ParallelGC.**
- **Tiered-compilation flags:** C1 only is 1.7× slower (profile). Not tried further.
- **`-fpmem`, `OffHeapDiskFPSet`:** nothing measurable (profile; the fingerprint set is 0.2 % of the
  samples). **Unchanged.** `-XX:MaxRAMPercentage=75` stays; it gives every process of `tlc.py --jobs N`
  a heap sized for the whole machine, a memory risk (two large runs at once were OOM-killed here,
  agent memory) but not a speed one.
- **Several models in one JVM:** not possible with TLC's command line: `tlc2.TLC.main` ends in
  `System.exit` on every path, and its configuration lives in static fields (`TLCGlobals` has 45).
- **`-noGenerateSpecTE`:** a violated invariant on `MCSkip` took 6.36 s with the trace spec and 6.53 s
  without (ranges overlapping): nothing to save per catch. **Not adopted** (the `_TTrace_` files are
  already ignored by git, and `tla_mutations.py` runs in a temporary copy).
- **`-checkpoint 0`: adopted.** By default TLC pauses every worker every 30 minutes to write its
  fingerprint set and queue (`TLCGlobals.doCheckPoint`; `0` disables it). `tlc.sh`'s metadir is a
  temporary directory deleted at exit, so no checkpoint is ever recovered: each is pure cost, on the
  runs over 30 minutes only (MCWhole, MCSharedTarget, MCDiamond, MCCutKeyed in CI). Seconds per
  checkpoint; too small for CI's noise rule (0.6–1.6) to show, so argued, not measured.

### Gate

- Counts: the quick tier, 62 of 62 rows `ok` with the pinned jar, `-checkpoint 0` and `tlc.sh`'s
  other flags unchanged ([`gate/`](gate)). Full models were not run here; none of the changes alters
  what TLC explores, and every CI gate since 2026-12-01 ran this build with their counts.
- Catches: `tla_mutations.py` through `tlc.sh --jar` on 13 rules of small models (S12, S13, S21, S22,
  S25, S26, S28, S29, S40, L5–L8): **13 of 13 caught by their recorded property**
  ([`gate/gate-mutations.txt`](gate/gate-mutations.txt)).
- Properties: no `.cfg` changed.

## Conclusion

**Adopt** the pin and `-checkpoint 0` (`change.diff`), on one condition: the maintainer uploads
`tla2tools.jar` (sha256 `71c10e61…aae7`) to a release `tla2tools-2026.12.01.201816` of this
repository before tlaplus' next build of master replaces `v1.8.0`; until then CI fetches it from
`v1.8.0`, and afterwards a missing mirror fails every TLC job loudly. **Reject** class-data sharing,
`-UsePerfData`, serial GC, `-noGenerateSpecTE` and `-fpmem` changes: within noise or slower. Workers:
**keep `auto`**; the 2024 bug is fixed in the pinned build. Expected effect on speed: none measurable;
the gain is reproducible counts and a TLC that changes only when lithia moves the pin.

Not measured here (CI's): the cost of one worker on T1's full models, and nothing else.
