// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// lithia-bench's cases, series, sizes and measuring constants, read from the cases.json it writes so this
// runner never drifts from them, and the values a correct run observes, as `cases.rs` computes them.

import { readFileSync } from "node:fs";
import { U64, work, wrap } from "./u64.ts";

const CASES: URL = new URL("../../../bench/cases.json", import.meta.url);

/** What a step observes: a plain integer, or a u64 where the case wraps. */
export type Observed = number | U64;

/** One case: its name and what one iteration does. */
export interface Case {
    readonly name: string;
    readonly what: string;
}

/** One point of a series: its x and the nodes and rounds it runs; a `fields` point has x fields. */
export interface Point {
    readonly x: number;
    readonly nodes: number;
    readonly rounds: number;
}

/** A line of runs over one axis. */
export interface Series {
    readonly name: string;
    readonly what: string;
    readonly axis: string;
    readonly points: readonly Point[];
}

/** The sizes the cases are built with, `cases.rs`'s constants. */
export interface Sizes {
    readonly deep: number;
    readonly broad: number;
    readonly diamonds: number;
    readonly tree: number;
    readonly create: number;
    readonly parallel: number;
    readonly work: number;
    readonly fields: number;
    readonly readers: number;
}

/** How `measure::sync` times a case, from `measure/mod.rs`; times in milliseconds. */
export interface Timing {
    readonly samples: number;
    readonly warmUp: number;
    readonly sample: number;
    readonly tail: number;
    readonly tailTime: number;
}

/** Everything read from lithia-bench's cases.json. */
export interface Bench {
    readonly cases: readonly Case[];
    readonly series: readonly Series[];
    readonly sizes: Sizes;
    readonly timing: Timing;
}

/** A field of a JSON object, or a description of what the file lacks. */
function field(value: unknown, name: string, at: string): unknown {
    if (typeof value !== "object" || value === null || Array.isArray(value)) {
        throw new Error(`cases.json: ${at} is not an object`);
    }
    if (!Object.hasOwn(value, name)) {
        throw new Error(`cases.json: ${at} has no ${name}`);
    }
    return Reflect.get(value, name);
}

function text(value: unknown, name: string, at: string): string {
    const found: unknown = field(value, name, at);
    if (typeof found !== "string") {
        throw new Error(`cases.json: ${at}.${name} is not a string`);
    }
    return found;
}

function integer(value: unknown, name: string, at: string): number {
    const found: unknown = field(value, name, at);
    if (typeof found !== "number" || !Number.isSafeInteger(found)) {
        throw new Error(`cases.json: ${at}.${name} is not an integer`);
    }
    return found;
}

function items(value: unknown, name: string, at: string): readonly unknown[] {
    const found: unknown = field(value, name, at);
    if (!Array.isArray(found) || found.length === 0) {
        throw new Error(`cases.json: ${at}.${name} is not a list of items`);
    }
    return found;
}

/** Reads the cases, series, sizes and timing from the cases.json lithia-bench writes. */
export function read(): Bench {
    const document: unknown = JSON.parse(readFileSync(CASES, "utf-8"));
    const cases: Case[] = items(document, "cases", "the file").map(
        (c: unknown, k: number): Case => ({ name: text(c, "name", `cases[${k}]`), what: text(c, "what", `cases[${k}]`) }),
    );
    const series: Series[] = items(document, "series", "the file").map((s: unknown, k: number): Series => {
        const at: string = `series[${k}]`;
        const points: Point[] = items(s, "points", at).map(
            (p: unknown, j: number): Point => ({
                x: integer(p, "x", `${at}.points[${j}]`),
                nodes: integer(p, "nodes", `${at}.points[${j}]`),
                rounds: integer(p, "rounds", `${at}.points[${j}]`),
            }),
        );
        return { name: text(s, "name", at), what: text(s, "what", at), axis: text(s, "axis", at), points };
    });
    const given: unknown = field(document, "sizes", "the file");
    const size: (name: string) => number = (name: string): number => integer(given, name, "sizes");
    const sizes: Sizes = {
        deep: size("deep"),
        broad: size("broad"),
        diamonds: size("diamonds"),
        tree: size("tree"),
        create: size("create"),
        parallel: size("parallel"),
        work: size("work"),
        fields: size("fields"),
        readers: size("readers"),
    };
    const times: unknown = field(document, "timing", "the file");
    const timing: Timing = {
        samples: integer(times, "samples", "timing"),
        warmUp: integer(times, "warmUp", "timing"),
        sample: integer(times, "sample", "timing"),
        tail: integer(times, "tail", "timing"),
        tailTime: integer(times, "tailTime", "timing"),
    };
    return { cases, series, sizes, timing };
}

/** The sum of `n` slots after iterations `1..=i`, each writing `i` to slot `i % n`. */
export function slotsSum(i: number, n: number): number {
    let sum: number = 0;
    for (let slot: number = 0; slot < n; slot++) {
        sum += Math.max(i - ((i + n - slot) % n), 0);
    }
    return sum;
}

/** What `readers` nodes per field, the `r`-th reading `field + r`, sum to once iteration `i` wrote field `i % n`. */
export function storeSum(i: number, n: number, readers: number): number {
    return readers * slotsSum(i, n) + (n * readers * (readers - 1)) / 2;
}

/** What the readers sum to once iteration `i` wrote `i + f` to every field `f`. */
export function allSum(i: number, n: number, readers: number): number {
    return readers * (n * i + (n * (n - 1)) / 2) + (n * readers * (readers - 1)) / 2;
}

/** Output `f` of `n` computed from `x`: `(x + n - f) / n`, so writing `i` changes only output `i % n`. */
export function output(x: number, n: number, f: number): number {
    return Math.floor((x + n - f) / n);
}

/** What the readers of the `n` outputs sum to once the source holds `i`. */
export function cellSum(i: number, n: number, readers: number): number {
    let sum: number = 0;
    for (let f: number = 0; f < n; f++) {
        sum += output(i, n, f);
    }
    return readers * sum + (n * readers * (readers - 1)) / 2;
}

/** The step of one diamond: `b = a + 1`, `c = 2a`, `d = b + c`. */
export function diamond(a: number): number {
    return a + 1 + a * 2;
}

/** The reader in `avoidable`: a threshold above `u64::MAX / 2` that no written value crosses. */
export function cut(x: number): number {
    return x > 9_223_372_036_854_775_807 ? 1 : 0;
}

/** What reading `width` nodes that each do `rounds` of work on `i + k` sums to, wrapping. */
export function parallelSum(i: number, width: number, rounds: number): U64 {
    let hi: number = 0;
    let lo: number = 0;
    for (let k: number = 0; k < width; k++) {
        const v: U64 = work(i + k, rounds);
        hi += v.hi;
        lo += v.lo;
    }
    return wrap(hi, lo);
}

/** The value a correct run of case `name` observes after iteration `i`. */
export function expected(name: string, s: Sizes): (i: number) => Observed {
    switch (name) {
        case "parallel":
            return (i: number): Observed => parallelSum(i, s.parallel, s.work);
        case "deep":
            return (i: number): Observed => i + s.deep;
        case "broad":
            return (i: number): Observed => {
                let sum: number = 0;
                for (let k: number = 0; k < s.broad; k++) {
                    sum += i + k;
                }
                return sum;
            };
        case "diamonds":
            return (i: number): Observed => {
                let a: number = i;
                for (let d: number = 0; d < s.diamonds; d++) {
                    a = diamond(a);
                }
                return a;
            };
        case "tree":
            return (i: number): Observed => slotsSum(i, s.tree);
        case "avoidable":
            return (): Observed => s.deep;
        case "create":
            return (i: number): Observed => i + s.create;
        case "store":
        case "store-split":
        case "store-projections":
        case "store-outputs":
            return (i: number): Observed => storeSum(i, s.fields, s.readers);
        case "store-all":
        case "store-create":
            return (i: number): Observed => allSum(i, s.fields, s.readers);
        case "cell":
        case "cell-outputs":
            return (i: number): Observed => cellSum(i, s.fields, s.readers);
        default:
            throw new Error(`no case ${name}: cases.rs has a case this runner lacks`);
    }
}

/** The value a correct run of a point of series `name` observes after iteration `i`. */
export function expectedPoint(name: string, point: Point): (i: number) => Observed {
    switch (name) {
        case "width":
        case "work":
            return (i: number): Observed => parallelSum(i, point.nodes, point.rounds);
        case "fields":
            return (i: number): Observed => slotsSum(i, point.nodes);
        default:
            throw new Error(`no series ${name}: cases.rs has a series this runner lacks`);
    }
}
