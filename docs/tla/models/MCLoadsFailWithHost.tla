\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsFailWithHost ----
\* An output that fails with its host-node, by a panic of the body or by its parents, and recovers with it.
EXTENDS OutputLoads
MCReads == {<<1, 1, "state">>, <<1, 1, "value">>}
====
