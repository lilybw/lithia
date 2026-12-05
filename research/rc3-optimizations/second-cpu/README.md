<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# second-cpu (O17): why a second CPU slows creation and wide writes here

Measurement only; no engine change. `BASE` 8ecc78c.

## Hypothesis

On the two-vCPU guest, `create` takes 6.2 ms at one CPU and 14.0 ms at two, `store-create` 0.56 and 1.09 ms,
`store-all` 65 and 143 µs, `broad` 517 and 662 µs, with the same allocations (HYPOTHESES.md, O17). Either
lithia's placement makes a second core cost more than it gives, or the guest's two vCPUs share one core.
Disproved as lithia's if a machine with real cores shows no slowdown from one CPU to two.

## Method

The hub's `survey/handoffs.py` on `BASE`'s harness at one and two CPUs, three repeats each: time per
iteration, CPU time on every thread, time in the kernel and thread switches, per iteration
([`cloud-handoffs.txt`](cloud-handoffs.txt)). Against it, the scheduling round's core sweep of rc.1 and
rc.2 on minas-tirith (AMD Ryzen 9 7950X3D, 16 cores, Windows, system allocator), in
`research/scheduling/comparisons/minas-tirith/README.md` on `research-and-development`.

## Results

On the guest, per iteration, median of three:

| case | CPUs | time | CPU time | in the kernel | voluntary switches | involuntary |
|---|---:|---:|---:|---:|---:|---:|
| create | 1 | 6.54 ms | 6.53 ms | 0.02 ms | 3.3 | 3.2 |
| create | 2 | 13.55 ms | 17.93 ms | 6.24 ms | 1 115 | 383 |
| store-create | 1 | 650 µs | 655 µs | 177 µs | 190 | 188 |
| store-create | 2 | 845 µs | 1 314 µs | 607 µs | 83 | 17 |
| store-all | 1 | 67.5 µs | 67.2 µs | 0 | 0 | 0 |
| store-all | 2 | 145.4 µs | 213.9 µs | 24 µs | 3.3 | 0.4 |
| broad | 1 | 542 µs | 541 µs | 0.2 µs | 0 | 0 |
| broad | 2 | 841 µs | 1 438 µs | 57 µs | 5.9 | 0.5 |

On minas-tirith, rc.2 at one and two CPUs: `create` 4.58 and 4.57 ms, `broad` 380 and 366 µs, faster again at
four and eight; rc.1 the same shape.

- **Creation hands its work across threads.** At two CPUs `create` makes about 1 500 thread switches an
  iteration where one CPU makes 6, and spends a third of its CPU time in the kernel. `store-create` spends a
  quarter of its time in the kernel already at one CPU (O18) and half at two.
- **Wide writes burn CPU on the second core.** `store-all` and `broad` switch threads only a few times, yet use
  2.6–3.2 times the CPU time of one CPU for the same work, in user code: a worker spinning for work, or the two
  vCPUs fighting over the same lines.
- **On real cores neither shows.** minas-tirith runs `create` as fast at two CPUs as at one and `broad` faster.
  Its two CPUs are likely one core's two hardware threads (Windows numbers them together), which is why it
  is the closer comparison; even so, no slowdown.

## Conclusion

**Verdict: the guest, mostly.** The slowdown is this machine's: its two vCPUs make every hand-off and every
shared line dear. lithia's part is what the guest magnifies: creation and freeing wake threads per node
(O18 targets it), and a write whose runs spread across workers pays for it on cores that share little. On
real cores that cost is below what a second core gives back.

- Instruction counts and one-CPU times stay this round's measure on this guest; two-CPU times here judge only
  changes aimed at hand-offs.
- To confirm on rc.3: `python3 research/profiling/run.py --cases create,store-create,store-all,broad
  --cpus 1,2,4,8 --stages times` on minas-tirith natively, and on Linux with `--stages times,threads` for the
  kernel time and switches.
