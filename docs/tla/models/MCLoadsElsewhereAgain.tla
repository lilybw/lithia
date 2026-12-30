\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsElsewhereAgain ----
\* A source node whose block emits an output up to twice over two polls, with loads whose code emits to the other output.
EXTENDS OutputLoads
MCReads == {<<2, 2, "value">>}
====
