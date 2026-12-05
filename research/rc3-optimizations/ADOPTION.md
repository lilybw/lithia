<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Adoption

What the round's adoption pull request must carry (PROTOCOL.md, phase 5). Written as experiments report;
complete once the round's combined experiment is measured.

## Decided so far

- **emit-once (R1):** adopt. The maintainer (2026-12-05): a derived host-node's `equals` runs at the emit,
  inside the body's poll, and an `emit` inside a comparator panics; spec §3.7 says so. A source host-node
  still compares at the land, since a write may come in between (rule 4, Case CB). Its two mutations
  (a second emit compared with the cell's value; a source host-node comparing at the emit) become kept
  mutations.
- **drop-wakes (O18):** decided at adoption. The 1 ms linger of a drop thread that drained twice within 1 ms
  is a time constant; the cap on extra drop threads at the available cores is not. The combined experiment
  measures it against a wake rule without a clock, and spec §10.3's wording follows the choice.
- **stream-flag (R5):** rejected for its saving (9 instructions a changed output), but sound and free: it may
  ride with emit-once. Found with it: at `BASE` an output's stream sets its host-node's `streamed` flag, so
  the host's own changes take the change sender's lock for nothing; fix that at adoption.
- **record-size (R3):** adopt, with its test that the node record's allocation stays at or under 1 000 bytes
  (glibc's 1 008-byte chunk; one more word reaches its slower path).
