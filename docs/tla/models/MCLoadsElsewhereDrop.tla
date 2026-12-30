\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsElsewhereDrop ----
\* A source node whose block hands over a load whose code emits to the other output, under a write or load from outside.
EXTENDS OutputLoads
MCReads == {<<2, 2, "value">>}
====
