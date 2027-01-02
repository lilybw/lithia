\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCWrittenAsReplaced ----
\* With one more emission for a node at work: a source, a maker that reads it, and a block it made that writes what it
\* captured, a second source. A reader made outside holds the block as the maker replaces it, and a handle that ends the
\* second source.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {}, {}, {4}>>
MCTargets == <<{}, {}, {}, {3}, {}>>
MCCreator == <<0, 0, 0, 2, 0>>
MCHold0 == <<<<1, 0, 1, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0, 0, 0>>>>
====
