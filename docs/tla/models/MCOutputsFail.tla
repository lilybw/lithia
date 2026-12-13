\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCOutputsFail ----
\* A derived node with two outputs that may panic and is disposed of (disposed = FAIL), over a source
\* under a write, and a reader (resilience = NONE) of the output its runs may never emit: the reader
\* fails with the node, the output emitted or not (spec 3.7 rule 5).
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}>>
MCCreatedBy == {}
MCDeferredBy == {}
MCSubNodeSet == {<<2, 1>>, <<2, 2>>}
MCReads == {<<3, 2, 2>>}
MCUnemitted == {<<2, 2>>}
====
