\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsElsewhereFails ----
\* The code of an output's load emits the host-node's own value, which its parents or a panic fail meanwhile.
EXTENDS OutputLoads
MCReads == {<<1, 0, "value">>, <<1, 0, "state">>}
====
