// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// lithia-bench's cases, series, sizes and measuring constants, read from its Rust sources so this runner
// never drifts from them, and the values a correct run observes, as `cases.rs` computes them.

import { readFileSync } from "node:fs";
import { U64, work, wrap } from "./u64.ts";

const BENCH: URL = new URL("../../../bench/src/", import.meta.url);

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

/** Everything read from lithia-bench. */
export interface Bench {
    readonly cases: readonly Case[];
    readonly series: readonly Series[];
    readonly sizes: Sizes;
    readonly timing: Timing;
}

function source(file: string): string {
    return readFileSync(new URL(file, BENCH), "utf-8");
}

/** The body of a Rust string literal, unescaped. */
function unescape(body: string): string {
    return body.replace(/\\(u\{([0-9a-fA-F]+)\}|.)/g, (_: string, escape: string, hex: string | undefined): string => {
        if (hex !== undefined) {
            return String.fromCodePoint(parseInt(hex, 16));
        }
        const simple: Record<string, string> = { n: "\n", t: "\t", r: "\r", "0": "\0", "\\": "\\", '"': '"', "'": "'" };
        const out: string | undefined = simple[escape];
        if (out === undefined) {
            throw new Error(`cases.rs: unknown escape \\${escape}`);
        }
        return out;
    });
}

const STRING: string = String.raw`"((?:[^"\\]|\\.)*)"`;

/** The text of `static NAME: [...] = [ ... ];` in `text`. */
function block(text: string, name: string): string {
    const found: RegExpMatchArray | null = text.match(new RegExp(String.raw`static ${name}: \[\w+; \d+\] = \[([\s\S]*?)\n\];`));
    if (found === null || found[1] === undefined) {
        throw new Error(`cases.rs: no static ${name}`);
    }
    return found[1];
}

/** Every integer and integer-array constant in `text`. */
function constants(text: string): Map<string, number | number[]> {
    const found: Map<string, number | number[]> = new Map<string, number | number[]>();
    Array.from(text.matchAll(/const (\w+): (?:u64|usize) = ([\d_]+);/g)).forEach((m: RegExpExecArray): void => {
        found.set(m[1]!, Number(m[2]!.replaceAll("_", "")));
    });
    Array.from(text.matchAll(/const (\w+): \[u64; \d+\] = \[([^\]]*)\];/g)).forEach((m: RegExpExecArray): void => {
        found.set(m[1]!, m[2]!.split(",").map((v: string): number => Number(v.trim().replaceAll("_", ""))));
    });
    return found;
}

function scalar(found: Map<string, number | number[]>, name: string): number {
    const value: number | number[] | undefined = found.get(name);
    if (typeof value !== "number" || !Number.isSafeInteger(value)) {
        throw new Error(`lithia-bench: no integer constant ${name}`);
    }
    return value;
}

function list(found: Map<string, number | number[]>, name: string): number[] {
    const value: number | number[] | undefined = found.get(name);
    if (!Array.isArray(value) || !value.every((v: number): boolean => Number.isSafeInteger(v))) {
        throw new Error(`lithia-bench: no integer array constant ${name}`);
    }
    return value;
}

/** A series' points, from its `points` closure: `LIST.iter().map(|v: &u64| (a, b, c))`. */
function points(body: string, name: string, found: Map<string, number | number[]>): Point[] {
    const m: RegExpMatchArray | null = body.match(
        /\{\s*(\w+)\.iter\(\)\.map\(\|(\w+): &u64\|\s*\(([^()]*)\)\)\.collect\(\)\s*\}/,
    );
    if (m === null) {
        throw new Error(`cases.rs: series ${name}'s points are not LIST.iter().map(|v: &u64| (x, nodes, rounds))`);
    }
    const values: number[] = list(found, m[1]!);
    const terms: string[] = m[3]!.split(",").map((t: string): string => t.trim());
    if (terms.length !== 3) {
        throw new Error(`cases.rs: series ${name}'s points are not (x, nodes, rounds)`);
    }
    const term: (t: string, v: number) => number = (t: string, v: number): number =>
        t === `*${m[2]!}` ? v : /^[\d_]+$/.test(t) ? Number(t.replaceAll("_", "")) : scalar(found, t);
    return values.map((v: number): Point => ({ x: term(terms[0]!, v), nodes: term(terms[1]!, v), rounds: term(terms[2]!, v) }));
}

/** Reads the cases, series and sizes from `cases.rs` and the timing from `measure/mod.rs`. */
export function read(): Bench {
    const text: string = source("cases.rs");
    const found: Map<string, number | number[]> = constants(text);
    const named: RegExp = new RegExp(String.raw`name: ${STRING},\s*what: ${STRING},`, "g");
    const cases: Case[] = Array.from(block(text, "CASES").matchAll(named)).map(
        (m: RegExpExecArray): Case => ({ name: unescape(m[1]!), what: unescape(m[2]!) }),
    );
    const entry: RegExp = new RegExp(String.raw`name: ${STRING},\s*what: ${STRING},\s*axis: ${STRING},\s*points: ([^\n]*)`, "g");
    const series: Series[] = Array.from(block(text, "SERIES").matchAll(entry)).map((m: RegExpExecArray): Series => {
        const name: string = unescape(m[1]!);
        return { name, what: unescape(m[2]!), axis: unescape(m[3]!), points: points(m[4]!, name, found) };
    });
    if (cases.length === 0 || series.length === 0) {
        throw new Error("cases.rs: found no cases or no series");
    }
    const sizes: Sizes = {
        deep: scalar(found, "DEEP"),
        broad: scalar(found, "BROAD"),
        diamonds: scalar(found, "DIAMONDS"),
        tree: scalar(found, "TREE"),
        create: scalar(found, "CREATE"),
        parallel: scalar(found, "PARALLEL"),
        work: scalar(found, "WORK"),
        fields: scalar(found, "FIELDS"),
        readers: scalar(found, "READERS"),
    };
    const measure: string = source("measure/mod.rs");
    const counts: Map<string, number | number[]> = constants(measure);
    const millis: (name: string) => number = (name: string): number => {
        const m: RegExpMatchArray | null = measure.match(new RegExp(String.raw`const ${name}: Duration = Duration::from_millis\((\d+)\);`));
        if (m === null) {
            throw new Error(`measure/mod.rs: no Duration::from_millis constant ${name}`);
        }
        return Number(m[1]!);
    };
    const timing: Timing = {
        samples: scalar(counts, "SAMPLES"),
        warmUp: millis("WARM_UP"),
        sample: millis("SAMPLE"),
        tail: scalar(counts, "TAIL"),
        tailTime: millis("TAIL_TIME"),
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
