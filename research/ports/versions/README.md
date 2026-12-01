<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# versions

PH1 in [`HYPOTHESES.md`](../HYPOTHESES.md): one value, a version per port, the filter on the child's
side. Round 1, from `BASE`. The work began before this hub existed, on `research/scheduling/rc2` at
`fa569be`; its first attempt, with the filter in the parent's release, is kept as branch
`research/ports/parent-filter` (`4571c84`). This branch carries the later attempts, rebased onto
`BASE` with their history.

## Hypothesis

Written after the first attempt, so not pre-registered. A node whose value is the product of its
ports, a diff naming the ports a commit changed, a stamp per port, and a child that takes from each
release only the change of the ports it reads, should:

- run a reader of one port only when that port changed, and never lose a change of a port it reads
  (completeness), with readers of one cell's ports always seeing one commit's ports (consistency);
- cost plain nodes within ±0.5% instructions on every compare case;
- cost a write that changes one port of P, with a reader per port, about one reader's run plus a
  small filter cost per other reader: far below one plain value's P runs and projections' P + 1.

**Disproved** if a plain-node case moves beyond +1% that no layout or inlining explains, or if a
filtered release can lose a change (a TLA+ property or a test fails).

## Guarantees

Spec §7 (glitch freedom, a node runs on its parents' latest values) holds port by port: a reader's
last run started after the last change of every port it reads once the scope settles (port-aware
`ScopeConsistent`), and `flush` waits for the readers whose ports a write changed (port-aware
`AbsorbedReleased`). Plain nodes keep every promise unchanged: their releases are rc.2's.

## Design

`crates/lithia/src/graph/ports.rs`, with small changes to `graph/node.rs`, `graph/header.rs`,
`expand/create.rs`, `options.rs`, `api.rs`, `protocol/propagate.rs` and the macro's options.

- **Declaring.** `Options::ports(count, diff)` gives a node up to 64 ports; `diff: fn(&K, &K) -> u64`
  returns the mask of ports that differ. `Options::reads(&[mask])` names, per dependency, the ports a
  child reads. Both are reached through a hidden `__layer` option of `node!`, which applies a
  function to the node's options (`#[doc(hidden)]`, left out of the macro's error messages): what
  lithion's `cell!` would expand to.
- **Committing.** A node with ports compares with its diff, which `Options::ports` makes its
  comparator: a value no port of which changed is equal and discarded. Each changed port's version
  takes the commit's stamp, stored before the node's version. A reflow changes every port.
- **Releasing.** A child that reads fewer than all ports of a parent with ports keeps, per parent
  index, the mask and a shared reference to that parent's versions. When a release from that
  parent reaches it, it takes, in place of the carry, `newest(mask)` capped at the carry, or none
  when that is older than the carry and the child's last run started after it (it has seen every
  change of those ports, and this release changed none of them), or when the release carries none.
  It does so both where an uncounted release decides whether to open an entry and where an entry
  records its newest change. The recovery test (`parents_changed_since`) does the same.
- **Unchanged.** Framing, `Release`, `Carry`, the drain, settle, the walk cut-off and chain roots
  are untouched: the filter is the child's, so a parent's release is the same with ports or
  without. A child that reads several ports of one parent still has one parent. A node with no
  ports and no partial reads pays one pointer in its header.
- **Linear in what it touches.** Storing and reading port versions walks only the set bits of the
  mask, so a filter costs the same for a reader of one of 2 ports as of one of 64.

The cap at `carry` keeps a release from carrying news newer than its write: a port changed by a
later write is released by that write, so a port reader takes from each write exactly what a plain
child would, minus the writes that change none of its ports. Nothing needs it: without it TLC finds
more states (546 247 against 530 977 on `MCPortsCut`, before the refinement below) and no property
fails, and the loom model passes. It is kept for that one-sentence semantics, at the cost of a `min`.

**Seen and older is none.** The first form, `min(newest(mask), carry)` alone, handed a reader of an
unchanged port the stamp of that port's last change: old, but some. lithia reads a stamp the child's
last run started after as a change that run absorbed, so the release joined the reader's run in
flight, and the writing scope's `flush` waited for a run that has nothing to do with its write.
`a_write_to_one_port_does_not_wait_for_a_reader_of_another` shows it: a write to port 0 from another
scope waited the test's full five seconds for a blocked reader of port 1. For lita, that is a write to
one output waiting on an unrelated reader's GPU work. The rule now hands none when the read ports'
newest change is older than the release's and seen; a change of a read port by this release that the
child's run absorbed still joins it. Dropping the "older than the release's" half breaks that:
`AbsorbedReleased` fails on `MCPortsAsync` (4 628 states) and `MCPortsCut` (19 066). The same
question sits in rc.2's open review finding (an uncounted release that ignores an absorbed change):
whatever rc.2's fix decides counts as absorbed, a port reader must count only changes of the ports
it reads, which this rule does.

### Why the filter is on the child's side

The first prototype carried the parent's versions in each `Release` and `Carry`, so the release
could filter: +1.2% to +1.9% instructions on the compare cases, from a larger `Release`, an `Arc`
clone and drop per release, and a dynamic call to read the header. Holding the versions in the
child, which needs them only where it reads partially, removes all of that; what remains is one
load and branch per child released and per commit.

### Concurrency

Port versions are stored with `Release` before the node's version, and the release that carries a
commit is created after it, so a child released for a commit sees at least that commit's port
stamps. A port's stamp only grows. A torn read across ports (one port from a later commit than
another) only raises `newest`, which the cap brings back to the release's own write; the later
write's release then finds the child's run already started after it. The loom model
`racing_writes_to_two_ports_run_each_reader_once` checks it: two writers in two scopes change one
port each, and in all 5 277 interleavings at three preemptions each reader runs once more, on the
latest value of its port.

## Verification

- **Edge tests** (`crates/test/tests/edge/ports.rs`): a child of one port reruns only when that port
  changes, an equal write runs nothing, framed releases below a join are filtered, a derived node's
  ports release only what changed, a reflow reruns every port's readers, and a recovered child
  ignores changes to ports it does not read. Undoing the release filter fails three of them;
  undoing the recovery filter fails the last.
- **Loom** (`crates/test/tests/loom/ports.rs`): racing writes to two ports, above.
- **Kept mutations** P1–P4 (`.github/scripts/mutations.py`): the release filter, caught by an edge
  test and by the loom model; the recovery filter; and the seen-and-older rule, caught by
  `a_write_to_one_port_does_not_wait_for_a_reader_of_another`.
- **`check.py full`** on rc.2's tip: fmt, clippy (also under the loom and lock cfgs), rustdoc, 319
  tests, the 62 loom models with and without the fast path, tools and mypy pass.
- **TLA+** (`docs/tla`, on `rc2-tla`'s spec): `Scheduling.tla` gains `Ports` and `Reads`, `{}` in
  every existing model, so each explores the states it did (ten rerun here, counts unchanged). The
  properties: `ScopeConsistent` (completeness), `AbsorbedReleased` and `DeferSeen` become
  port-aware, equal to the old ones without ports, and `PortsPrecise` flags a run of a port reader
  that no change of a port it reads justifies (precision). Five models pass:

  | model | what | states |
  | --- | --- | --: |
  | `MCPorts` | two ports, a reader of each, their join; a write and one it defers | 81 718 |
  | `MCPortsCut` | two ports, a reader of each, a solo region; two racing writes | 479 857 |
  | `MCPortsAsync` | an async reader of one port; two racing writes | 85 321 |
  | `MCPortsDerived` | a derived node with two ports, a reader of each, their join | 12 944 |
  | `MCPortsRecover` | a parent-failed port reader recovering | 5 971 |

  Undoing the release filter fails `PortsPrecise` on four of them within 3 seconds; filtering every
  change away fails `ScopeConsistent` or `AbsorbedReleased`; undoing the recovery filter fails
  `PortsPrecise` on `MCPortsRecover`; handing none for every seen change, not only older ones, fails
  `AbsorbedReleased`. `MCPorts` with racing writes did not finish in 28 minutes
  here and belongs in `extended.yml`.

## Results

From [`instructions/claude-cloud.json`](instructions/claude-cloud.json): instructions per iteration
under callgrind, `(110 − 10 fixed iterations) / 100`, one worker, every thread, this branch's engine
(`896b7d5`) against `BASE` (`fe01e12`, rc.2's engine at `228591d`). Earlier runs on the same engine
moved each plain case by up to half a percent.

**Plain nodes:**

| case | BASE | versions | change |
| --- | --: | --: | --: |
| deep | 420 729 | 421 445 | +0.17% |
| broad | 4 102 248 | 4 124 832 | +0.55% |
| diamonds | 152 273 | 153 519 | +0.82% |
| tree | 43 970 | 44 117 | +0.33% |
| avoidable | 9 923 | 9 913 | -0.10% |
| create | 46 963 995 | 47 039 592 | +0.16% |

Within ±0.5% but for diamonds (+0.8%; +0.7% to +1.0% over three runs): what a plain node pays is one
pointer in its header (8 bytes) and one load and branch per child released and per commit. Three
things were needed to get there, each found by profiling:

- The filter moved to the child's side. Carrying the parent's versions in each `Release`
  (`parent-filter`) cost +1.2% to +1.9%: a larger `Release`, an `Arc` per release, a dynamic call for
  the header.
- `frame_child` lost its inlining into `frame` when `propagate.rs` grew, +1% on diamonds alone;
  `#[inline(always)]` restores rc.2's code.
- The diff first lived in a field of `Node<K>`. With the header's pointer that grew `Node<u64>` by
  16 bytes to 992, its allocation crossed glibc's large-bin boundary (1 024-byte chunks), and
  creation cost +1.9%, all of it inside `malloc`. The diff is now a third kind of comparator
  (`Equals::ports`), so `Node<K>` keeps its size.

**Per port, per node, per emit.** A source of P ports (`Vec<u64>`), R readers per port each reading
one, K ports changed per write (`crates/compare/examples/ports_sweep.rs`); runs per write in
brackets:

| what | ports | plain value | projections |
| --- | --: | --: | --: |
| commit, no readers, P = 8, K = 1 / 8 | 7 527 / 7 588 | 7 441 / 7 439 | — |
| commit, no readers, P = 64, K = 1 / 64 | 8 327 / 8 872 | 7 872 / 6 494 | — |
| one port of 8 changes, a reader each | 14 304 (1) | 43 182 (8) | 48 876 (9) |
| one port of 64 changes, a reader each | 25 683 (1) | 269 888 (64) | 283 448 (65) |
| 8 of 64 change | 56 313 (8) | 269 899 (64) | 308 572 (72) |
| 16 of 64 change | 88 107 (16) | 271 025 (64) | 344 834 (80) |
| all 64 change | 278 428 (64) | 273 957 (64) | 539 122 (128) |
| all 16 of 16 change | 78 123 (16) | 77 300 (16) | 144 784 (32) |
| create and drop, P = 8, a reader each | 179 825 | 157 788 | 335 972 |
| create and drop, P = 64, a reader each | 1 358 447 | 1 274 363 | 2 572 211 |

Read per unit:

- **Per port of a node, per commit:** about 9 instructions when one port changes (the diff compares
  every port) and 13 when all do (a version store per changed port). The diff is the cell's own
  code; a field-by-field `PartialEq` costs the same order for a plain value.
- **Per reader of an unchanged port, per write:** about 200 instructions (a lock, the filter, no
  entry), whatever the port count; a reader's run costs about 4 000. Before the port loops walked
  only set bits, a reader of one of 64 ports cost about 900.
- **Per emit, per changed port:** the runs of that port's readers and nothing measurable besides
  (64 ports: about 4 000 instructions per changed port, one reader's run). With every port changing,
  ports cost +1.1% (16) to +1.6% (64) over one plain value.
- **Per node, at creation:** within the rows' noise (±7% between runs here) for 8 ports, +6.6% for
  64 (about 1 300 instructions per reader: a box for its reads and one `Arc` clone). Projections
  cost about twice.
- **Memory:** every node +8 bytes. A node with ports: a 24-byte box and an `Arc` of 32 bytes plus 8
  per port. A reader of some ports: a 24-byte box and 16 bytes per parent.

**The cell of the first comparison** (8 ports, 4 readers each, `crates/compare/examples/ports.rs`):

| variant | one port changes | runs | every port changes | runs |
| --- | --: | --: | --: | --: |
| ports | 29 516 | 4 | 142 641 | 32 |
| projections | 64 477 | 12 | 183 604 | 40 |
| plain | 138 731 | 32 | 140 523 | 32 |

## Against rc.2

The prototype is rebased on rc.2's current tip (`228591d`, which added the comparator on a clone and
the wave pruning since `fa569be`) and keeps rc.2's behaviour for plain nodes, but rc.2 itself is not
settled: H16's extended CI run and glitch-property review, the TLA+ combination of `OneEnd` and
`CutOff` (here taken from `rc2-tla` as it stands), H8, the spec and CHANGELOG wording and the time
constants are open, and so is the review's finding that an uncounted release ignores an absorbed
change (its fix, on `rc2-absorbed`, is not pushed). Ports sit exactly there: the filter decides what a
port reader's uncounted release carries, in the arm that finding is about. Whatever rc.2's fix takes
for an absorbed change (a stamp the child's last run started after), a port reader must take only
changes of the ports it reads, which the seen-and-older rule already gives it: a write that changed
none of them carries nothing, so it is neither a change nor an absorbed one. The rebase onto the fix
should keep `AbsorbedReleased` and the port models green and `a_write_to_one_port_does_not_wait_for_a_reader_of_another`
passing; if the fix opens entries for every stamp at most the last run's start, that test is the one
that will say so. A PR is best opened on `nightly` once rc.2 is merged there, as a `verify/ports`
branch.

## Conclusion

**Adopt**, with the filter on the child's side and the seen-and-older rule, behind a hidden API (PH7),
after rc.2 and its absorbed-change fix. Plain nodes pay one header pointer and one load and branch
per release and commit, within noise on the compare cases; one changed port of 64 costs a tenth of
one plain value; every port changing costs +1.7–2.3%. Left for later: PH5 (framing only readers of
changed ports) and PH6 (one allocation per reader).
