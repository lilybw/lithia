\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsNested ----
\* Loads whose own code emits a value or hands over another load, and may panic after it, under a change of a parent:
\* each is an item of the load, which ends nothing before it.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>}
====
