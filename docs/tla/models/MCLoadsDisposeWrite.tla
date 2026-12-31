\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsDisposeWrite ----
\* A source node whose body may panic, disposed of under `disposed: FAIL`, over an output that does not withstand its
\* failures and that is written meanwhile.
EXTENDS OutputLoads
MCReads == {<<1, 1, "state">>, <<1, 1, "value">>}
====
