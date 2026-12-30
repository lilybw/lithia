\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsElsewhereOwn ----
\* The code of an output's load emits the host-node's own value, whose own load has failed, and with it another output.
EXTENDS OutputLoads
MCReads == {<<1, 2, "state">>, <<1, 0, "value">>}
====
