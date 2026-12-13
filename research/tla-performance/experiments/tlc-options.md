<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# T7 `tlc-options`: TLC and JVM options

Branch `research/tla-performance/tlc-options` from BASE `0fdd4c0`; survey: profile ("The jar", "TLC and
JVM options"), literature L15.

**Hypothesis.** Three questions, no model changed. (1) A pinned jar, fetched from a URL that keeps
serving it and checked by sha256, makes runs reproducible; *disproved if* no URL serves a fixed v1.8.0
build and no other pin is practical. (2) The 2024 multi-worker temporal bug is fixed in the pinned build
(keep `-workers auto`) or temporal checks need one worker. (3) Start-up options save 0.3–0.8 s per small
run (AppCDS), `-noGenerateSpecTE` a fraction of a second per catch, `-checkpoint 0` seconds per long run;
*disproved if* within the noise of five interleaved repeats.

## Change

`docs/tla/tlc.sh`: pins TLC `2026.12.01.201816` (git `faafd17`, sha256
`71c10e61d3ffe3b55549a9915142f5e2da106449d83119ee5418524ac719aae7`); tries a mirror (a release
`tla2tools-2026.12.01.201816` of lithia) then tlaplus' `v1.8.0`; accepts only that sha256, keeps the jar
as `target/tla2tools-2026.12.01.201816.jar`, checks it every run (about 15 ms), fails loudly otherwise;
warns on another jar in `TLA_TOOLS`; `tlc.sh --jar` prints the jar; `-checkpoint 0`.
`tla_mutations.py` takes its jar from `tlc.sh --jar`.

## Evidence

- No public URL serves one v1.8.0-line build for good: `v1.8.0` and `rolling` assets are replaced on
  every master build (both served `71c10e61…aae7` on 2026-12-03); CalVer tags have no assets (404);
  Maven Central has only `1.8.0-SNAPSHOT`; nightly.tlapl.us is rolling. The round's earlier jar
  `2026.11.28.004411` (`40a7882`, `df7cef5d…2469`) differs only by `faafd17`, which lithia does not use.
- Workers: tlaplus #971 fixed by `c61bad9` (2024-07-25), an ancestor of the pin; #1523 (an SCC scan could
  report success, any worker count) fixed by `bfe0877` (2026-11-27), in the pin, not in `bc1b506`
  (2026-11-19). Open at `faafd17`: #1515 (`EXCEPT` on a lazy function), which neither spec uses.
- Start-up: `Starting...` 0.4–0.6 s after `java` starts; about 35 s of the quick tier's 62 rows, 3 % of
  its 20 one-worker minutes. AppCDS (9.9 MB archive) medians 2.27 → 2.22 s (`MCDefer`), 2.43 → 2.32
  (`MCReflowBack`), 2.85 → 2.82 (`MCFastRise`), 6.42 → 6.72 (`MCSkip`), all overlapping. Serial GC
  2.27 → 2.17, 2.43 → 2.31, 2.85 → 2.64, 6.42 → 6.01 (overlapping), 6 % slower on `MCCutChain`.
  `-XX:-UsePerfData` within noise. `-noGenerateSpecTE`: a violation on `MCSkip` 6.36 s with the trace spec,
  6.53 s without. Several models in one JVM: impossible (`tlc2.TLC.main` ends in `System.exit`; 45 static
  fields in `TLCGlobals`).
- Gate: quick tier 62 of 62 `ok` with the pin and `-checkpoint 0` (1 184 s of TLC); 13 of 13 sampled catches
  (S12, S13, S21, S22, S25, S26, S28, S29, S40, L5–L8) by their recorded property. Fetch 0.7 s; a wrong
  checksum fails after three rounds (7.7 s).
- After the write-up (ADOPTION.md): in CI the pinned jar downloaded, matched its sha256 and checked
  `MCDefer` and `MCWhole` with their counts (run 47017863867); T1's full models on four workers took
  MCReflow 5, MCSharedTarget 11, MCWhole 15 min (run 47017859722).

## Verdict

**Adopt** the pin and `-checkpoint 0` (`tlc.sh`'s metadir is deleted at exit, so a checkpoint is never
recovered; argued, not measured). **Reject** AppCDS, `-UsePerfData`, serial GC, `-noGenerateSpecTE`,
`-fpmem` and fingerprint-set changes: within noise or slower. **Keep `-workers auto`.** Expected speed
effect: none measurable; the gain is reproducible counts.

**The maintainer (2026-12-03):** no pin, too much hassle; only `-checkpoint 0` goes in
(`verify/tlc-checkpoint`).

## Pitfalls

- Without the pin, `tlc.sh` fetches only when `target/tla2tools.jar` is missing: a cached jar older than
  2026-11-27 lacks #1523's fix (an SCC scan could pass a liveness violation). Delete it to refetch.

- The maintainer must upload the jar to the mirror release before tlaplus' next master build replaces
  `v1.8.0`; until then every TLC job fails loudly once it is replaced.
- A pin older than `c61bad9` must run every `.cfg` with `PROPERTIES` on one worker; a fix upstream after
  the pin stays out until the pin moves. On a pin move, rerun `tools/settoseq/` and `tools/acyclic-toy/`.
- `-XX:MaxRAMPercentage=75` gives each process of `tlc.py --jobs N` a heap sized for the whole machine
  (two large runs at once were OOM-killed here): a memory risk, not a speed one.

Full folder: research/tla-performance/tlc-options/ at 691afd7
