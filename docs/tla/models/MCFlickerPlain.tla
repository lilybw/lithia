\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCFlickerPlain ----
\* Nodes without sub-nodes of their own stabilize their state and error, each through its own stamp
\* (spec 3.4, 7.6): a plain source under a write, read by its state's reader alone, and a plain derived
\* node of it that may panic, read by its state's reader and its error's. Either stamp moves alone or
\* both together; each reader reruns only for a change of its own, and a write of the source whose
\* delivery stabilizes nothing reaches no reader of its state (ParentFilter).
EXTENDS Scheduling

MCParents == <<{}, {1}, {2}, {2}, {1}>>
MCTargets == <<{}, {}, {}, {}, {}>>
MCBatches == <<{1}>>
MCCreatedBy == {}
MCDeferredBy == {}
MCSubNodeSet == {<<1, 1>>, <<2, 1>>}
MCReads == {<<3, 2, StateStamp>>, <<4, 2, ErrorStamp>>, <<5, 1, StateStamp>>}
====
