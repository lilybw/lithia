\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCFlickerPassing ----
\* A node whose runs may panic, under three writes: a rerun after a failure is superseded within its first poll, and
\* the node shows its failure until the next run decides (spec 7.3 item 4, 7.6).
EXTENDS Scheduling
MCParents == <<{}, {1}>>
MCTargets == <<{}, {}>>
MCBatches == <<{1}, {1}, {1}>>
====
