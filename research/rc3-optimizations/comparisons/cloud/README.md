<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# rc.3 experiments on cloud

Speed-up over the baseline: the baseline's median time divided by the experiment's, per CPU count. *≈* marks a result within noise, where the experiment's fastest-to-slowest range overlaps the baseline's.

## Ubuntu 24.04.5 LTS

Intel(R) Xeon(R) Processor, 2 cores, 8 GiB; rustc 1.97.0 (2d8144b78 2026-07-07); system allocator; base `a1030a60efac`.

### parallel

| experiment | 1 CPU | 2 CPUs |
|---|---:|---:|
| baseline | 1.00× (2.05 ms) | 1.00× (1.18 ms) |

### deep

| experiment | 1 CPU | 2 CPUs |
|---|---:|---:|
| baseline | 1.00× (48.9 µs) | 1.00× (51.8 µs) |

### broad

| experiment | 1 CPU | 2 CPUs |
|---|---:|---:|
| baseline | 1.00× (517 µs) | 1.00× (662 µs) |

### diamonds

| experiment | 1 CPU | 2 CPUs |
|---|---:|---:|
| baseline | 1.00× (17.5 µs) | 1.00× (18.0 µs) |

### tree

| experiment | 1 CPU | 2 CPUs |
|---|---:|---:|
| baseline | 1.00× (5.13 µs) | 1.00× (5.22 µs) |

### avoidable

| experiment | 1 CPU | 2 CPUs |
|---|---:|---:|
| baseline | 1.00× (1.18 µs) | 1.00× (1.21 µs) |

### create

| experiment | 1 CPU | 2 CPUs |
|---|---:|---:|
| baseline | 1.00× (6.19 ms) | 1.00× (14.0 ms) |

### store

| experiment | 1 CPU | 2 CPUs |
|---|---:|---:|
| baseline | 1.00× (8.77 µs) | 1.00× (9.09 µs) |

### store-all

| experiment | 1 CPU | 2 CPUs |
|---|---:|---:|
| baseline | 1.00× (65.3 µs) | 1.00× (143 µs) |

### store-split

| experiment | 1 CPU | 2 CPUs |
|---|---:|---:|
| baseline | 1.00× (5.30 µs) | 1.00× (5.32 µs) |

### store-projections

| experiment | 1 CPU | 2 CPUs |
|---|---:|---:|
| baseline | 1.00× (24.3 µs) | 1.00× (27.1 µs) |

### store-create

| experiment | 1 CPU | 2 CPUs |
|---|---:|---:|
| baseline | 1.00× (562 µs) | 1.00× (1.09 ms) |

### cell

| experiment | 1 CPU | 2 CPUs |
|---|---:|---:|
| baseline | 1.00× (10.0 µs) | 1.00× (10.9 µs) |

### width at 10 000

| experiment | 1 CPU | 2 CPUs |
|---|---:|---:|
| baseline | 1.00× (325 ms) | 1.00× (176 ms) |

### work at 0

| experiment | 1 CPU | 2 CPUs |
|---|---:|---:|
| baseline | 1.00× (32.3 µs) | 1.00× (54.4 µs) |

### fields at 62

| experiment | 1 CPU | 2 CPUs |
|---|---:|---:|
| baseline | 1.00× (4.33 µs) | 1.00× (4.30 µs) |
