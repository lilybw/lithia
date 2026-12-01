\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCPortsToldSource ----
\* A source with two ports that tells its status, under a write and a second one its batch defers: one
\* child reads the status port, the other its value ports by default. Told changes raise the carries
\* of its writes' releases as well; only the status reader reruns for them.
EXTENDS Scheduling
MCParents == <<{}, {1}, {1}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{1}, {1}>>
MCCreatedBy == {}
MCDeferredBy == {<<1, 2>>}
MCPortSet == {<<1, 1>>, <<1, 2>>}
MCReads == {<<2, 1, StatusPort>>}
====
