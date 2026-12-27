\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadProgressItems ----
\* A load whose code emits a value and then awaits for ever, beside one that lands: the value of each run's comes.
EXTENDS LoadProgress
MCScript == <<<<1, "items">>, <<2, "load">>>>
====
