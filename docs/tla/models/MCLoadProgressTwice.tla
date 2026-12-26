\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadProgressTwice ----
\* A body that emits two loads for one output each run: the second lands, though the first of its run was protected.
EXTENDS LoadProgress
MCScript == <<<<1, "load">>, <<1, "load">>>>
====
