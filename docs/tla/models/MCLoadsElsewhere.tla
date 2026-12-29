\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsElsewhere ----
\* A load whose own code emits a value or a load to its own output, or to the other one of the node.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>, <<2, 2, "value">>}
====
