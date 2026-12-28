\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsBlock ----
\* An async source: its block emits nothing, and its own value is a load that the run hands over as it starts; written,
\* loaded or refreshed from outside meanwhile.
EXTENDS OutputLoads
MCReads == {<<1, 0, "value">>, <<1, 0, "state">>}
====
