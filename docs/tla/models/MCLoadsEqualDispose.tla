\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsEqualDispose ----
\* The body emits what an output holds, and its host-node is disposed of in the same poll.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>, <<2, 1, "state">>}
====
