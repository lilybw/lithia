\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCOutputsWhole ----
\* A derived node with two outputs over a source, and a reader of both, under two racing writes: each
\* run's emits publish as one item (spec 3.7 rule 2), a superseded run's are discarded, and a run of the
\* reader that may have read part of an item is never its last.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}, {1}>>
MCCreatedBy == {}
MCDeferredBy == {}
MCSubNodeSet == {<<2, 1>>, <<2, 2>>}
MCReads == {}
MCUnemitted == {}
====
