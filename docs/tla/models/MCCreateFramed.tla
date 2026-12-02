\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCCreateFramed ----
\* MCCreate with the async node under batches = WHOLE, so its source's region is not solo and the write
\* is framed: the created node's entries wait on the counted obligations its parent still owes.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}>>
====
