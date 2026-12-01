\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCPortsAsync ----
\* An async reader of one port of a source with two, under two racing writes: a write of the other
\* port while the reader's run is in flight neither supersedes it nor starts another.
EXTENDS Scheduling
MCParents == <<{}, {1}>>
MCTargets == <<{}, {}>>
MCBatches == <<{1}, {1}>>
MCCreatedBy == {}
MCPortSet == {<<1, 1>>, <<1, 2>>}
MCReads == {<<2, 1, 1>>}
====
