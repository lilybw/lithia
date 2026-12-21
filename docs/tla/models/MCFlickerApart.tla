\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCFlickerApart ----
\* MCSubNodesFlickerAsync with its state and error stamped apart (spec 3.4): its runs suspend, so a
\* stabilization between polls may move the state stamp alone, as a rerun's pending that keeps its error
\* does, the error stamp alone, as failing anew does, or both, as a failure and a recovery do. A reader
\* of its state and one of its error each rerun only for a change of what they read.
EXTENDS Scheduling

MCParents == <<{}, {1}, {2}, {2}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}>>
MCCreatedBy == {}
MCDeferredBy == {}
MCSubNodeSet == {<<2, 1>>}
MCReads == {<<3, 2, StateStamp>>, <<4, 2, ErrorStamp>>}
====
