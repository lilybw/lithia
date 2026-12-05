\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCTrustWriter ----
\* A source x, an effect d on it and an effect w on d that writes x: support flows round the cycle
\* x, d, w, so once x's last handle drops, what a starting point at x finds behind it, w, owes its
\* support to x. With a writer registered a starting point trusts nothing it reaches.
EXTENDS Lifetimes
MCParents == <<{}, {1}, {2}>>
MCTargets == <<{}, {}, {1}>>
MCCreator == <<0, 0, 0>>
MCHold0 == <<<<1, 0, 0>>, <<0, 0, 0>>>>
MCLeased0 == <<<<0, 0, 0>>, <<0, 0, 0>>>>
====
