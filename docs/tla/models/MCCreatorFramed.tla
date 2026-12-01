\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCCreatorFramed ----
\* MCCreator with the created node under batches = WHOLE, so the source's region is not solo and its
\* writes are framed: the created node waits, gated, while a framed entry of its creator is pending.
EXTENDS Scheduling
MCParents == <<{}, {1}, {1}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}, {1}>>
MCCreatedBy == {<<2, 3>>}
====
