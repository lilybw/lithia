\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCOutputsFeedOwn ----
\* A feed, an async source block with an output, created from outside, and a reader of its own value and of the
\* output, under a write to either: one to the output stops nothing, one to its own value stops the block, whose
\* output keeps the value it has (spec 3.7 rule 4), and an emit it makes after that is refused.
EXTENDS Scheduling
MCParents == <<{}, {1}, {1}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}>>
MCCreatedBy == {}
MCDeferredBy == {}
MCSubNodeSet == {<<1, 0>>, <<1, 1>>}
MCReads == {<<2, 1, 0>>, <<3, 1, 1>>}
MCUnemitted == {}
====
