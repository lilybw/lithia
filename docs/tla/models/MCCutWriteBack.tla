\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCCutWriteBack ----
\* Under the cut-off, a body in the unframed region writes the region's root again: its run's
\* delivery frames the propagation window, upgrading the entries and runs the wave left uncounted, and the writer is cut.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {1}, {}>>
MCBatches == <<{1}>>
MCCreatedBy == {}
====
