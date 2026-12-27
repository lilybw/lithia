\* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
---- MODULE MCLoadCycleHanded ----
\* Two bodies whose outputs await what they were handed, each output's reader writing what the other body reads: a load
\* that waits for a protected one lands on the chains of both, which one batch may have begun, and the cycle ends.
EXTENDS LoadCycle
====
