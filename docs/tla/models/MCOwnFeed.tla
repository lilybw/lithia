\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCOwnFeed ----
\* An async source block that emits its node's own value as it goes and may return one more, created from
\* outside, and its child, under a write (spec 3.6, 8): the block's emits stop nothing, the write stops the
\* block, and an emit it makes after that is refused.
EXTENDS Scheduling
MCParents == <<{}, {1}>>
MCTargets == <<{}, {}>>
MCBatches == <<{1}>>
====
