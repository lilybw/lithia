\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCOutputsFeed ----
\* A feed, an async source block with two outputs, created from outside, and a reader of each output,
\* under a write to one output: the block keeps running and emitting (spec 3.7 rule 4), and each
\* write or item reruns only the readers of the outputs it names.
EXTENDS Scheduling
MCParents == <<{}, {1}, {1}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}>>
MCCreatedBy == {}
MCDeferredBy == {}
MCSubNodeSet == {<<1, 1>>, <<1, 2>>}
MCReads == {<<2, 1, 1>>, <<3, 1, 2>>}
MCUnemitted == {}
====
