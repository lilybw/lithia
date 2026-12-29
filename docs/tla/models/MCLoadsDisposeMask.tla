\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsDisposeMask ----
\* The same under `disposed: MASK` or `PEND`: a panic of the body fails the output, and the disposal does not.
EXTENDS OutputLoads
MCReads == {<<1, 1, "state">>, <<1, 1, "value">>}
====
