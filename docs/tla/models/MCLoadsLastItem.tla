\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsLastItem ----
\* A parent that changes and is then disposed of, while another one fails the node, recovers or is disposed of too.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>}
====
