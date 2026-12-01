\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCPortsTold ----
\* A derived node with two ports that tells its status, under a write: one child reads the status port,
\* the other its value ports by default. Told changes raise the carries of its releases at
\* any open obligation; only the status reader reruns for them, and it does before flush returns.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}, {2}>>
MCTargets == <<{}, {}, {}, {}>>
MCBatches == <<{1}>>
MCCreatedBy == {}
MCDeferredBy == {}
MCPortSet == {<<2, 1>>, <<2, 2>>}
MCReads == {<<3, 2, StatusPort>>}
====
