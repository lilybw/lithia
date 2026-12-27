\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsDisposeWrite ----
\* A source node with an output that does not withstand it disposed under `disposed: FAIL`, and written.
EXTENDS OutputLoads
MCReads == {<<1, 1, "state">>, <<1, 1, "value">>}
====
