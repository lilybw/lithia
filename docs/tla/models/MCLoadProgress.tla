\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadProgress ----
\* A value, two loads of any length and one that never resolves, under parents that may change for ever.
EXTENDS LoadProgress
MCScript == <<<<1, "value">>, <<2, "load">>, <<3, "load">>, <<4, "load">>>>
====
