\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsSuspend ----
\* A body that may suspend before or after it emits a load, under two changes of a parent: a run superseded in flight
\* takes its load with it, and input that waits for a protected one holds no window open.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>}
====
