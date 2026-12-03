<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# TLA+ performance

Research into making lithia's TLC models faster without checking less, by the scheduling research's
method: survey, hypotheses, culling, experiments on branches, measured verdicts, one adoption. TLC is
the slowest part of lithia's verification: the full models take hours in CI, and every spec change
waits on them.

- [PROTOCOL.md](PROTOCOL.md): the procedure, the equivalence gate and the measurement rules.
- [HYPOTHESES.md](HYPOTHESES.md): candidates and their culling.
- [ADOPTION.md](ADOPTION.md): what the adoption carries, kept up to date as experiments finish.
- [survey](experiments/survey.md): the profile of TLC on these models, the literature, a review of the models.
- [experiments/](experiments/): one outline per experiment (hypothesis, change, evidence, verdict, pitfalls).
- [tools/](tools/README.md): the scripts and probe specs a later change reruns.
