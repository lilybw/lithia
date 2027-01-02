\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsNestedAgain ----
\* MCLoadsNested under two changes, so that the last run finds a value there, without readers and panics.
EXTENDS OutputLoads
MCReads == {}
====
