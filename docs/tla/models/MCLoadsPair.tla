\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsPair ----
\* Two outputs, each loaded by every run, and a reader of both, under a change of a parent: it settles on one run's.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>, <<1, 2, "value">>}
====
