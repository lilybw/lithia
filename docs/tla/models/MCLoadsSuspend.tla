\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsSuspend ----
\* A body that may suspend before or after it emits a load, under two changes of a parent: the load of a run
\* superseded in flight goes on, and input that waits for the run after it holds no window open once that is suspended.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>}
====
