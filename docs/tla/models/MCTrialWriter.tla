\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCTrialWriter ----
\* With counted support, a loop made by a writer's registration: a source a, and an effect e on a that
\* writes a, created on one thread while the other may drop a's last handle; the trial that lets the
\* loop go finds it only through the marks the registration spread.
EXTENDS Lifetimes
MCParents == <<{}, {1}>>
MCTargets == <<{}, {1}>>
MCCreator == <<0, 0>>
MCHold0 == <<<<1, 0>>, <<0, 0>>>>
MCLeased0 == <<<<0, 0>>, <<0, 0>>>>
====
