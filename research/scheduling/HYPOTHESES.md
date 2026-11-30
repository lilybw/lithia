<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# Hypotheses

Candidates for cutting scheduling overhead, gathered in phase 1 and culled in phase 2 (see
[PROTOCOL.md](PROTOCOL.md)). Each entry keeps its decision and the reason for it.

## Template

### H<n>: <name>

- **Idea:** what changes, in a few sentences.
- **Where the time goes today:** the profile, instruction counts or timings that point here.
- **Expected effect:** which cases move, by roughly how much, at which core counts.
- **Guarantees at risk:** spec sections it could weaken, or none.
- **Cost to try:** small, medium or large, and what makes it so.
- **Sources:** papers, systems or code it draws on.
- **Decision:** *open*, *go*, *later* or *dropped*, with one line why.
