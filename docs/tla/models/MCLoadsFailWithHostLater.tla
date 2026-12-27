\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsFailWithHostLater ----
\* The same as its body, past its first poll, gives that output a value while a parent of its node fails.
EXTENDS OutputLoads
MCReads == {<<1, 1, "state">>, <<1, 1, "value">>}
====
