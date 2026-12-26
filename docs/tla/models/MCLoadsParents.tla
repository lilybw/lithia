\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsParents ----
\* A parent that changes, fails the node and recovers while an output of it waits for its load.
EXTENDS OutputLoads
MCReads == {<<1, 1, "state">>}
====
