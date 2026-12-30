\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadProgressSuspend ----
\* A body that emits a value and two loads, one of which never resolves, and is then suspended for ever: each run ends
\* only as the next change supersedes it.
EXTENDS LoadProgress
MCScript == <<<<1, "value">>, <<2, "load">>, <<3, "load">>>>
====
