\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCCutMixed ----
\* Under the cut-off, one batch writes a solo source and a source over a diamond: the first goes
\* unframed, the second is framed as before.
EXTENDS Scheduling
MCParents == <<{}, {}, {1}, {2}, {2}, {4, 5}>>
MCTargets == <<{}, {}, {}, {}, {}, {}>>
MCBatches == <<{1, 2}>>
MCCreatedBy == {}
====
