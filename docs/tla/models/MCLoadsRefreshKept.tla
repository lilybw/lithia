\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadsRefreshKept ----
\* A keyed refresh whose new block may emit nothing where the one before left a load.
EXTENDS OutputLoads
MCReads == {<<1, 1, "value">>}
====
