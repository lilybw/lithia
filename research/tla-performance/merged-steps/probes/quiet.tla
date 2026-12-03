* SPDX-FileCopyrightText: 2026 lithia Authors
\* SPDX-License-Identifier: MPL-2.0
\* Definitions probe.py appends to Scheduling.tla: whether Quiet, once reached, stays.
QuietStays == [][Quiet => Quiet']_vars
QuietForever == <>[]Quiet
