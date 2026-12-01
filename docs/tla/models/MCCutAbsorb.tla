\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCCutAbsorb ----
\* A source and its reader under three writes, with the cut-off on: a run for the first reads the
\* second and the third supersedes it, so the second's uncounted release finds its change in the
\* handover the run left.
EXTENDS Scheduling
MCParents == <<{}, {1}>>
MCTargets == <<{}, {}>>
MCBatches == <<{1}, {1}, {1}>>
MCCreatedBy == {}
====
