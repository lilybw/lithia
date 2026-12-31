\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsOwnFails ----
\* The loads that two runs hand over for the node's own value, which may fail, with an output that fails with it.
EXTENDS OutputLoads
MCReads == {<<1, 0, "state">>, <<1, 1, "state">>}
====
