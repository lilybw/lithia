\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsEmit ----
\* A body of two polls that emits a value or a load twice, in either order, or never, under a change of a parent.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>}
====
