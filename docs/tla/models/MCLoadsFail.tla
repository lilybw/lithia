\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsFail ----
\* A body and its loads that may panic, under a change of a parent: a load fails its output alone, a panic each.
EXTENDS OutputLoads
MCReads == {<<1, 1, "state">>}
====
