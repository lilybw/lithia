\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsEqualFails ----
\* A first value equal to what an output holds from `init`, and a failure of its host-node by its parents.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>, <<2, 1, "state">>}
====
