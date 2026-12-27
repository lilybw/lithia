\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCWorkMaker ----
\* A source, a maker on it and a node the maker makes, which reads another source: work at each, against the
\* maker's next run, which releases what it made, and the drops of the handles.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {4}, {}>>
MCTargets == <<{}, {}, {}, {}>>
MCCreator == <<0, 0, 2, 0>>
MCHold0 == <<<<1, 1, 0, 0>>, <<0, 0, 0, 1>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
====
