\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCAsyncBlock ----
\* A keyed async source under two refreshes and two writes, each block emitting once at most before it returns its value:
\* the last block brought or write shows, once each has settled, whatever was refused, replaced or stopped on the way.
EXTENDS AsyncBlock
====
