\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCPortsToldAsync ----
\* An async node with a port that tells its status, under a write: its runs suspend, so told changes
\* may raise the carries of releases between polls. One child reads the status port, the other the
\* value port and the status port; each reruns only for a change of a port it reads.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}, {2}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}>>
MCCreatedBy == {}
MCDeferredBy == {}
MCPortSet == {<<2, 1>>}
MCReads == {<<3, 2, StatusPort>>, <<4, 2, 1>>, <<4, 2, StatusPort>>}
====
