// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// lithia-bench's `measure::sync` on Node: a warm-up, then samples of a calibrated number of iterations,
// checked after each sample, then iterations timed one by one for the tail. Allocations are not
// counted: V8 allocates on a garbage-collected heap and has no count of allocations to read.

import type { Observed, Timing } from "./cases.ts";
import { U64, same } from "./u64.ts";

/** Single iterations timed one by one: how many, their median, 99th and 99.9th percentile and slowest. */
export interface Tail {
    readonly iterations: number;
    readonly p50: number;
    readonly p99: number;
    readonly p999: number;
    readonly max: number;
}

/** Nanoseconds per iteration: the median, fastest and slowest sample, and the tail; no tail with `fixed`. */
export interface Stats {
    readonly median: number;
    readonly min: number;
    readonly max: number;
    readonly samples: number;
    readonly iterations: number;
    readonly tail: Tail | null;
}

function show(value: Observed): string {
    return value.toString();
}

function check(name: string, expected: (i: number) => Observed, i: number, seen: Observed): void {
    const want: Observed = expected(i);
    if (typeof want === "number" && !Number.isSafeInteger(want)) {
        throw new Error(`${name}: iteration ${i} expects ${want}, past the integers a double holds exactly`);
    }
    const ok: boolean =
        typeof want === "number" ? seen === want : seen instanceof U64 && same(seen, want);
    if (!ok) {
        throw new Error(`${name}: iteration ${i} observed ${show(seen)}, a correct run observes ${show(want)}`);
    }
}

function tail(times: number[]): Tail {
    times.sort((a: number, b: number): number => a - b);
    const at: (q: number) => number = (q: number): number =>
        times[Math.min(Math.max(Math.ceil(times.length * q), 1), times.length) - 1]!;
    return { iterations: times.length, p50: at(0.5), p99: at(0.99), p999: at(0.999), max: at(1) };
}

/** Times `step(i)`, which writes for iteration `i` and returns what it observed, checked against `expected(i)`. */
export function sync(
    name: string,
    expected: (i: number) => Observed,
    step: (i: number) => Observed,
    timing: Timing,
    fixed: number | null,
): Stats {
    let i: number = 0;
    let started: number = performance.now();
    let warm: number = 0;
    while (warm < 1 || (fixed === null && (warm < 3 || performance.now() - started < timing.warmUp))) {
        i += 1;
        check(name, expected, i, step(i));
        warm += 1;
    }
    const each: number = (performance.now() - started) / warm;
    const iterations: number = fixed ?? Math.max(Math.ceil(timing.sample / each), 1);
    const samples: number = fixed === null ? timing.samples : 1;
    const times: number[] = [];
    for (let s: number = 0; s < samples; s++) {
        const start: number = performance.now();
        let seen: Observed = 0;
        for (let n: number = 0; n < iterations; n++) {
            i += 1;
            seen = step(i);
        }
        times.push(Math.round((performance.now() - start) * 1e6) / iterations);
        check(name, expected, i, seen);
    }
    times.sort((a: number, b: number): number => a - b);
    const stats: (t: Tail | null) => Stats = (t: Tail | null): Stats => ({
        median: times[Math.floor(times.length / 2)]!,
        min: times[0]!,
        max: times[times.length - 1]!,
        samples: times.length,
        iterations,
        tail: t,
    });
    if (fixed !== null) {
        return stats(null);
    }
    const singles: number[] = [];
    started = performance.now();
    while (singles.length < timing.tail && (singles.length < 10 || performance.now() - started < timing.tailTime)) {
        i += 1;
        const start: number = performance.now();
        const seen: Observed = step(i);
        singles.push(Math.round((performance.now() - start) * 1e6));
        check(name, expected, i, seen);
    }
    return stats(tail(singles));
}
