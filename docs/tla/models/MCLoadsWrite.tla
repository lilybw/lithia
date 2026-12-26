\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsWrite ----
\* A source node whose block loads its own value or its output, under two writes or loads from outside to either.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>, <<1, 1, "state">>}
====
