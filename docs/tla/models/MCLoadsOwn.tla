\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsOwn ----
\* The load of a source node's own value fails, and an output with it that does not withstand that.
EXTENDS OutputLoads
MCReads == {<<1, 0, "state">>, <<1, 1, "state">>}
====
