\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLastMakerLoop ----
\* A source, a maker that reads it, a node it makes that reads the source and writes it, already made, and a node made
\* outside that reads that one. The source and what the maker made hold each other. The cycle ends as the maker runs
\* again and replaces its node, but not while the node outside reads it and is held: all of them live on, also once the
\* maker is disposed of. Without that handle the rerun ends it, as the handle's drop does later.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {1}, {3}>>
MCTargets == <<{}, {}, {1}, {}>>
MCCreator == <<0, 0, 2, 0>>
MCHold0 == <<<<0, 1, 0, 0>>, <<0, 0, 0, 1>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
====
