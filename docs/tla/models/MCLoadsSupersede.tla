\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsSupersede ----
\* An output whose load, which may panic, every run emits, under two changes of a parent: the second run's takes the
\* place of the first's, protected, and the third's waits beside it.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>}
====
