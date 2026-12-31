\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsEqual ----
\* A source node whose block emits a value or a load to its output, under a write or a load from outside, where each value
\* may be the one there. One reader reads the output's value and another its state.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>, <<2, 1, "state">>}
====
