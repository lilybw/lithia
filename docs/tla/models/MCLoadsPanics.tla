\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsPanics ----
\* A body that panics again and again after it handed over a load: the loads go on, each protected in its turn.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>}
====
