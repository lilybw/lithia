\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsDispose ----
\* One of two loaded outputs disposed, or the host-node, which one of them withstands, whatever is on its way.
EXTENDS OutputLoads
MCReads == {<<1, 1, "state">>, <<1, 2, "value">>}
====
