\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsSupersede ----
\* An output whose load, which may panic, every run emits, under two changes of a parent: a rerun drops the first load,
\* the second is protected, and the third waits beside it.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>}
====
