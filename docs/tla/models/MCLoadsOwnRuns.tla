\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsOwnRuns ----
\* A derived node whose runs give its own value or a load of it, or panic, under two changes of a parent.
EXTENDS OutputLoads
MCReads == {<<1, 0, "value">>, <<1, 0, "state">>}
====
