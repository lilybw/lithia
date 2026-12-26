\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsPair ----
\* An output each run gives a value and one it gives a load, and a reader of both, under two changes of a parent: at rest
\* it has read the last run's, though the first output was ahead meanwhile.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>, <<1, 2, "value">>}
====
