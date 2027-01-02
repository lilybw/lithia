\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCWrittenAsScoped ----
\* With one more emission for a node at work: a source, a scoped node that reads it and writes what it captured,
\* a second source, and a reader. Without a handle of its own the scoped node lives by the reader's, and goes on
\* supporting the second source.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {}, {2}>>
MCTargets == <<{}, {3}, {}, {}>>
MCCreator == <<0, 0, 0, 0>>
MCHold0 == <<<<1, 1, 1, 1>>>>
MCLeased0 == <<<<0, 0, 0, 0>>>>
====
