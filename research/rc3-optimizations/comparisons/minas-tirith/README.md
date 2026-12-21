<!-- SPDX-FileCopyrightText: 2026 lithia Authors -->
<!-- SPDX-License-Identifier: MPL-2.0 -->

# rc.3 experiments on minas-tirith

Speed-up over the baseline: the baseline's median time divided by the experiment's, per CPU count. *≈* marks a result within noise, where the experiment's fastest-to-slowest range overlaps the baseline's.

## Microsoft Windows 11 Home 10.0.26300

AMD Ryzen 9 7950X3D 16-Core Processor, 16 cores, 32 threads, 63 GiB; rustc 1.97.0 (2d8144b78 2026-07-07); mimalloc allocator; base `8ecc78cd6517`.

### parallel

| experiment | 1 CPU | 2 CPUs | 4 CPUs | 8 CPUs | 16 CPUs |
|---|---:|---:|---:|---:|---:|
| baseline | 1.00× (1.54 ms) | 1.00× (851 µs) | 1.00× (468 µs) | 1.00× (304 µs) | 1.00× (239 µs) |
| heavy-spread | ≈1.00× (1.53 ms) | ≈1.04× (821 µs) | ≈0.99× (471 µs) | ≈1.10× (276 µs) | ≈1.07× (225 µs) |

### broad

| experiment | 1 CPU | 2 CPUs | 4 CPUs | 8 CPUs | 16 CPUs |
|---|---:|---:|---:|---:|---:|
| baseline | 1.00× (366 µs) | 1.00× (350 µs) | 1.00× (268 µs) | 1.00× (202 µs) | 1.00× (186 µs) |
| heavy-spread | ≈1.00× (367 µs) | ≈0.95× (367 µs) | ≈1.00× (268 µs) | ≈0.99× (204 µs) | ≈1.01× (184 µs) |

### create

| experiment | 1 CPU | 2 CPUs | 4 CPUs | 8 CPUs | 16 CPUs |
|---|---:|---:|---:|---:|---:|
| baseline | 1.00× (3.51 ms) | 1.00× (3.44 ms) | 1.00× (3.26 ms) | 1.00× (3.37 ms) | 1.00× (3.27 ms) |
| heavy-spread | ≈1.00× (3.52 ms) | ≈1.00× (3.43 ms) | ≈0.97× (3.36 ms) | ≈1.00× (3.36 ms) | ≈0.99× (3.29 ms) |

### deep

| experiment | 1 CPU | 2 CPUs | 4 CPUs | 8 CPUs | 16 CPUs |
|---|---:|---:|---:|---:|---:|
| baseline | 1.00× (35.4 µs) | 1.00× (34.4 µs) | 1.00× (33.8 µs) | 1.00× (34.4 µs) | 1.00× (33.7 µs) |
| heavy-spread | ≈1.00× (35.6 µs) | ≈0.99× (34.9 µs) | ≈0.92× (36.6 µs) | ≈0.95× (36.2 µs) | ≈0.97× (34.6 µs) |

### width at 10 000

| experiment | 1 CPU | 2 CPUs | 4 CPUs | 8 CPUs | 16 CPUs |
|---|---:|---:|---:|---:|---:|
| baseline | 1.00× (243 ms) | 1.00× (128 ms) | 1.00× (63.6 ms) | 1.00× (32.7 ms) | 1.00× (17.0 ms) |
| heavy-spread | ≈1.01× (240 ms) | ≈1.01× (126 ms) | ≈1.00× (63.8 ms) | ≈1.01× (32.5 ms) | ≈1.01× (16.8 ms) |

### work at 0

| experiment | 1 CPU | 2 CPUs | 4 CPUs | 8 CPUs | 16 CPUs |
|---|---:|---:|---:|---:|---:|
| baseline | 1.00× (22.7 µs) | 1.00× (22.9 µs) | 1.00× (22.8 µs) | 1.00× (23.2 µs) | 1.00× (23.2 µs) |
| heavy-spread | ≈0.97× (23.3 µs) | ≈0.98× (23.3 µs) | ≈0.98× (23.3 µs) | ≈1.00× (23.2 µs) | ≈0.95× (24.4 µs) |
