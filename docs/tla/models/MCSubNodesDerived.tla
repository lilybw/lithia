\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCSubNodesDerived ----
\* A derived node with two sub-nodes over a source, a reader of each and their join, under a write and a
\* second one its batch defers: a run changes some of its sub-nodes, and each reader takes only its own.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}, {2}, {3, 4}>>
MCTargets == <<{}, {}, {}, {}, {}>>
MCBatches == <<{1}, {1}>>
MCCreatedBy == {}
MCDeferredBy == {<<1, 2>>}
MCSubNodeSet == {<<2, 1>>, <<2, 2>>}
MCReads == {<<3, 2, 1>>, <<4, 2, 2>>}
====
