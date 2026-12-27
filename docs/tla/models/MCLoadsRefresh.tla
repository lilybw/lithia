\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsRefresh ----
\* A keyed refresh replaces a source node's block while its run emits, and its loads, or a write, are on their way.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>}
====
