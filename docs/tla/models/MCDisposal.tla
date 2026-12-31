\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCDisposal ----
\* Sources a and b, an effect e on both and a child d of e, created later. Disposing of b leaves e to a; disposing of e
\* stops e alone: d, made before or after, has a ghost for its only parent, and stays as long as a handle holds it.
EXTENDS Lifetimes
MCParents == <<{}, {}, {1, 2}, {3}>>
MCTargets == <<{}, {}, {}, {}>>
MCCreator == <<0, 0, 0, 0>>
MCHold0 == <<<<1, 1, 0, 0>>, <<0, 0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0, 0>>, <<0, 0, 0, 0>>>>
====
