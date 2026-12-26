\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsSupersede ----
\* An output whose load every run emits, under two changes of a parent: supersession, a replacement run protected until
\* its load has landed, and input that waits for it.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>, <<1, 1, "state">>}
====
