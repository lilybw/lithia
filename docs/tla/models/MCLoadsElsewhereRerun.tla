\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsElsewhereRerun ----
\* A load whose own code emits to the other output, as its node reruns.
EXTENDS OutputLoads
MCReads == {<<2, 2, "value">>}
====
