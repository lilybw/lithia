\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCReflowTwice ----
\* Two writers reflow one derived node with a child: each seed holds its entry until its children are
\* framed, so the other delivery's evaluation leaves it alone.
EXTENDS Scheduling
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {}>>
MCBatches == <<{2}, {2}>>
====
