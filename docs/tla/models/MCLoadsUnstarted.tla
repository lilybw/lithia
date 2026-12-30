\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsUnstarted ----
\* The loads that a block handed over for an output as the node was made, written or disposed before the block starts.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>, <<1, 1, "state">>, <<1, 0, "value">>}
====
