<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# O17 `second-cpu`: why a second CPU slows creation and wide writes here

Branch `research/rc3-optimizations/second-cpu` (tip `7988d76`) from BASE `8ecc78c`. Measurement only, no
engine change. Measured on `cloud`, the 2-vCPU KVM guest, with the survey's `handoffs.py`, against the
scheduling round's core sweep of rc.1 and rc.2 on minas-tirith (AMD Ryzen 9 7950X3D, 16 cores, Windows).

**Hypothesis.** On the guest `create` took 6.2 ms at one CPU and 14.0 ms at two, `store-create` 0.56 and
1.09 ms, `store-all` 65 and 143 µs, `broad` 517 and 662 µs, with the same allocations. Either lithia's
placement makes a second core cost more than it gives, or the guest's two vCPUs share one core.
*Disproved as lithia's if* a machine with real cores shows no slowdown from one CPU to two.

## Result

Per iteration on the guest, median of three:

| case | CPUs | time | CPU time | in the kernel | voluntary switches |
|---|---:|---:|---:|---:|---:|
| create | 1 | 6.54 ms | 6.53 ms | 0.02 ms | 3.3 |
| create | 2 | 13.55 ms | 17.93 ms | 6.24 ms | 1 115 |
| store-create | 1 | 650 µs | 655 µs | 177 µs | 190 |
| store-create | 2 | 845 µs | 1 314 µs | 607 µs | 83 |
| store-all | 1 | 67.5 µs | 67.2 µs | 0 | 0 |
| store-all | 2 | 145.4 µs | 213.9 µs | 24 µs | 3.3 |
| broad | 1 | 542 µs | 541 µs | 0.2 µs | 0 |
| broad | 2 | 841 µs | 1 438 µs | 57 µs | 5.9 |

- Creation hands its work across threads: about 1 500 switches an iteration at two CPUs against 6, a third
  of its CPU time in the kernel. Wide writes use 2.6–3.2 times the CPU time in user code at two CPUs.
- On minas-tirith rc.2 runs `create` as fast at two CPUs as at one (4.58 and 4.57 ms) and `broad` faster
  (380 and 366 µs).

## Verdict

**The guest, mostly**: its two vCPUs make every hand-off and shared line dear. lithia's part is what the
guest magnifies: creation and freeing wake threads per node (O18). Instruction counts and one-CPU times
stay the round's measure on this guest; two-CPU times there judge only changes aimed at hand-offs.

**Decided**: measurement only, nothing to adopt. Confirming on rc.3 natively (`research/profiling/run.py
--cases create,store-create,store-all,broad --cpus 1,2,4,8 --stages times` on minas-tirith) is not
recorded in this round.

Full folder: `research/rc3-optimizations/second-cpu/` at `617fe7a`.
