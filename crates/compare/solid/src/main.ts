// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Runs lithia-bench's cases on Solid 2.0 and writes its results as lithia-compare writes the Rust
// libraries': `node src/main.ts [--out DIR] [--only LIB] [--case NAME] [--fixed N]`, to DIR/solid/<os>.json;
// `--check` reads the cases and checks this runner knows each of them, running none.
// Each case and series point runs in a fresh Node process, so V8's type feedback and heap from one
// case never shape the next one's code or collections.

import { execFileSync, spawnSync } from "node:child_process";
import type { SpawnSyncReturns } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import os from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import type { Bench, Case, Observed, Point, Series } from "./cases.ts";
import { expected, expectedPoint, read } from "./cases.ts";
import type { Stats, Tail } from "./measure.ts";
import { sync } from "./measure.ts";
import type { Graph } from "./solid.ts";
import { build } from "./solid.ts";
import { selfTest } from "./u64.ts";

const ROOT: string = fileURLToPath(new URL("../../../../", import.meta.url));
const USAGE: string = "usage: node src/main.ts [--out DIR] [--only LIB] [--case NAME] [--fixed N] | --check";
const NAME: string = "solid";
const PACKAGE: string = "@solidjs/signals";
const API: string =
    "createSignal, createMemo (eager and equality-checked, as by default) and createRoot from @solidjs/signals, " +
    "Solid 2.0's reactive core, which solid-js re-exports in its browser build (on Node, solid-js resolves to its " +
    "server build, which does not react); a store is createStore of an array, read by index, and cell-outputs' " +
    "outputs are a createProjection";
const HOW: string =
    "on Node's one thread, each case in a fresh process; each write runs in flush(), which applies it and " +
    "recomputes the memos it reaches, then every leaf is read; the parallel cases' xorshift runs on two 32-bit " +
    "halves, JavaScript having no 64-bit integer but BigInt; the times include V8's garbage collection, and " +
    "allocations are not counted";

/** A JSON value; `Float` marks an f64, which serde_json writes with a decimal point. */
type Json = null | boolean | number | string | Float | readonly Json[] | { readonly [key: string]: Json };

class Float {
    readonly value: number;

    constructor(value: number) {
        this.value = value;
    }
}

/** An f64 as serde_json writes it: the shortest digits that round-trip, `.0` on an integer. */
function float(v: number): string {
    if (!Number.isFinite(v)) {
        return "null";
    }
    const size: number = Math.abs(v);
    if (size !== 0 && (size < 1e-5 || size >= 1e16)) {
        return v.toExponential().replace("e+", "e");
    }
    return Number.isInteger(v) ? `${v}.0` : `${v}`;
}

/** `value` as serde_json's pretty printer writes it, keys sorted as its map sorts them. */
function serialize(value: Json, indent: string): string {
    if (value === null) {
        return "null";
    }
    if (value instanceof Float) {
        return float(value.value);
    }
    if (typeof value === "number") {
        if (!Number.isSafeInteger(value)) {
            throw new Error(`${value} is not an integer`);
        }
        return `${value}`;
    }
    if (typeof value === "boolean" || typeof value === "string") {
        return JSON.stringify(value);
    }
    const inner: string = `${indent}  `;
    if (Array.isArray(value)) {
        const items: readonly Json[] = value;
        return items.length === 0
            ? "[]"
            : `[\n${items.map((v: Json): string => inner + serialize(v, inner)).join(",\n")}\n${indent}]`;
    }
    const object: { readonly [key: string]: Json } = value as { readonly [key: string]: Json };
    const keys: string[] = Object.keys(object).sort();
    return keys.length === 0
        ? "{}"
        : `{\n${keys.map((k: string): string => `${inner}${JSON.stringify(k)}: ${serialize(object[k]!, inner)}`).join(",\n")}\n${indent}}`;
}

function flag(args: readonly string[], name: string): string | null {
    const at: number = args.indexOf(name);
    return at >= 0 && at + 1 < args.length ? args[at + 1]! : null;
}

/** A command's trimmed standard output, empty when it cannot run. */
function command(program: string, args: readonly string[]): string {
    try {
        return execFileSync(program, args, { cwd: ROOT, encoding: "utf-8", stdio: ["ignore", "pipe", "ignore"] }).trim();
    } catch {
        return "";
    }
}

function text(path: string): string {
    try {
        return readFileSync(path, "utf-8");
    } catch {
        return "";
    }
}

function nonEmpty(value: string): string | null {
    return value === "" ? null : value;
}

function integer(value: string): number | null {
    const n: number = Number(value);
    return value !== "" && Number.isSafeInteger(n) ? n : null;
}

/** The CPUs the process may run on: its affinity on Linux, else every logical CPU. */
function allowed(): number[] {
    const list: RegExpMatchArray | null = text("/proc/self/status").match(/^Cpus_allowed_list:\s*(\S+)$/m);
    if (list !== null) {
        return list[1]!.split(",").flatMap((range: string): number[] => {
            const [from, to]: number[] = range.split("-").map((v: string): number => Number(v));
            const end: number = to ?? from!;
            return Array.from({ length: end - from! + 1 }, (_: unknown, k: number): number => from! + k);
        });
    }
    return Array.from({ length: os.availableParallelism() }, (_: unknown, k: number): number => k);
}

interface Machine {
    readonly cpu: string;
    readonly osVersion: string;
    readonly physicalCores: number | null;
    readonly memoryBytes: number | null;
}

/** What the operating system reports about the machine, read as lithia-bench's `environment.rs` reads it. */
function machine(system: string): Machine {
    if (system === "linux") {
        const cpuinfo: string = text("/proc/cpuinfo");
        const cores: Set<string> = new Set<string>();
        let pkg: string = "";
        cpuinfo.split("\n").forEach((line: string): void => {
            const id: RegExpMatchArray | null = line.match(/^(physical id|core id)[\s:]*(.*)$/);
            if (id?.[1] === "physical id") {
                pkg = id[2]!;
            } else if (id?.[1] === "core id") {
                cores.add(`${pkg}/${id[2]!}`);
            }
        });
        const memory: RegExpMatchArray | null = text("/proc/meminfo").match(/^MemTotal:\s*(\d+)\s*kB/m);
        return {
            cpu: cpuinfo.match(/^model name[\s:]*(.*)$/m)?.[1] ?? "",
            osVersion: text("/etc/os-release").match(/^PRETTY_NAME="?([^"\n]*)"?$/m)?.[1] ?? "",
            physicalCores: cores.size === 0 ? null : cores.size,
            memoryBytes: memory === null ? null : Number(memory[1]!) * 1024,
        };
    }
    if (system === "macos") {
        return {
            cpu: command("sysctl", ["-n", "machdep.cpu.brand_string"]),
            osVersion: `${command("sw_vers", ["-productName"])} ${command("sw_vers", ["-productVersion"])}`.trim(),
            physicalCores: integer(command("sysctl", ["-n", "hw.physicalcpu"])),
            memoryBytes: integer(command("sysctl", ["-n", "hw.memsize"])),
        };
    }
    if (system === "windows") {
        const script: string =
            "$p = Get-CimInstance Win32_Processor; $o = Get-CimInstance Win32_OperatingSystem; " +
            "$c = Get-CimInstance Win32_ComputerSystem; ($p | Select-Object -First 1).Name; " +
            "$o.Caption + ' ' + $o.Version; ($p | Measure-Object -Property NumberOfCores -Sum).Sum; $c.TotalPhysicalMemory";
        const lines: string[] = command("powershell", ["-NoProfile", "-Command", script])
            .split("\n")
            .map((l: string): string => l.trim());
        return {
            cpu: lines[0] ?? "",
            osVersion: lines[1] ?? "",
            physicalCores: integer(lines[2] ?? ""),
            memoryBytes: integer(lines[3] ?? ""),
        };
    }
    return { cpu: "", osVersion: "", physicalCores: null, memoryBytes: null };
}

function system(): string {
    const names: Record<string, string> = { linux: "linux", darwin: "macos", win32: "windows" };
    return names[process.platform] ?? process.platform;
}

function variable(name: string): string | null {
    return process.env[name] ?? null;
}

/** The machine, runtime and run these results come from, with the keys lithia-bench records. */
function environment(fixed: number | null): Json {
    const sys: string = system();
    const found: Machine = machine(sys);
    const cpus: number[] = allowed();
    const arches: Record<string, string> = { x64: "x86_64", arm64: "aarch64", ia32: "x86" };
    return {
        host: nonEmpty(os.hostname()),
        os: sys,
        os_version: nonEmpty(found.osVersion),
        arch: arches[process.arch] ?? process.arch,
        cpu: found.cpu,
        physical_cores: found.physicalCores,
        logical_cores: cpus.length,
        memory_bytes: found.memoryBytes,
        cpus: cpus.length,
        cpu_list: cpus,
        cpu_limit: "none",
        fixed_iterations: fixed,
        rustc: null,
        profile: null,
        allocator: null,
        tokio: null,
        node: process.version,
        v8: process.versions.v8,
        runner_image: variable("ImageOS"),
        runner_image_version: variable("ImageVersion"),
        commit: variable("GITHUB_SHA") ?? nonEmpty(command("git", ["describe", "--always", "--dirty", "--abbrev=12"])),
        run: variable("GITHUB_RUN_ID"),
        unix_time: Math.floor(Date.now() / 1000),
    };
}

function timings(stats: Stats): Json {
    const tail: Tail | null = stats.tail;
    return {
        median_ns: new Float(stats.median),
        min_ns: new Float(stats.min),
        max_ns: new Float(stats.max),
        samples: stats.samples,
        iterations_per_sample: stats.iterations,
        tail:
            tail === null
                ? null
                : {
                      iterations: tail.iterations,
                      p50_ns: new Float(tail.p50),
                      p99_ns: new Float(tail.p99),
                      p999_ns: new Float(tail.p999),
                      max_ns: new Float(tail.max),
                  },
        allocations_per_iteration: null,
        allocated_bytes_per_iteration: null,
    };
}

function report(what: string, stats: Stats): void {
    const tail: string =
        stats.tail === null
            ? ""
            : `; p99 ${stats.tail.p99.toFixed(0)}, p99.9 ${stats.tail.p999.toFixed(0)}, slowest single ${stats.tail.max.toFixed(0)}`;
    console.log(
        `${NAME.padEnd(9)} ${what.padEnd(17)} median ${stats.median.toFixed(0).padStart(12)} ns  (fastest ` +
            `${stats.min.toFixed(0)}, slowest ${stats.max.toFixed(0)}; ${stats.samples} samples of ${stats.iterations}${tail})`,
    );
}

function isTail(v: unknown): v is Tail {
    return (
        typeof v === "object" &&
        v !== null &&
        ["iterations", "p50", "p99", "p999", "max"].every((k: string): boolean => typeof Reflect.get(v, k) === "number")
    );
}

function isStats(v: unknown): v is Stats {
    if (typeof v !== "object" || v === null) {
        return false;
    }
    const tail: unknown = Reflect.get(v, "tail");
    return (
        ["median", "min", "max", "samples", "iterations"].every((k: string): boolean => typeof Reflect.get(v, k) === "number") &&
        (tail === null || isTail(tail))
    );
}

/** Measures one case or series point in a fresh Node process and returns its stats. */
function measured(part: readonly string[], fixed: number | null): Stats {
    const args: string[] = [
        ...process.execArgv,
        fileURLToPath(import.meta.url),
        ...(fixed === null ? [] : ["--fixed", `${fixed}`]),
        "--one",
        ...part,
    ];
    const done: SpawnSyncReturns<string> = spawnSync(process.execPath, args, {
        encoding: "utf-8",
        stdio: ["ignore", "pipe", "inherit"],
        maxBuffer: 1 << 20,
    });
    if (done.status !== 0) {
        throw new Error(`${part.join(" ")} failed${done.error === undefined ? "" : `: ${done.error.message}`}`);
    }
    const parsed: unknown = JSON.parse(done.stdout);
    if (!isStats(parsed)) {
        throw new Error(`${part.join(" ")} printed no stats`);
    }
    return parsed;
}

/** Runs one case or series point here and prints its stats: the child's half of `measured`. */
function one(bench: Bench, part: readonly string[], fixed: number | null): void {
    const [kind, name, at]: (string | undefined)[] = [part[0], part[1], part[2]];
    let graph: Graph;
    let want: (i: number) => Observed;
    let label: string;
    if (kind === "case" && name !== undefined) {
        graph = build(name, bench.sizes, bench.sizes.parallel, bench.sizes.work);
        want = expected(name, bench.sizes);
        label = name;
    } else if (kind === "point" && name !== undefined && at !== undefined) {
        const series: Series | undefined = bench.series.find((s: Series): boolean => s.name === name);
        const point: Point | undefined = series?.points[Number(at)];
        if (point === undefined) {
            throw new Error(`no point ${at} of series ${name}`);
        }
        graph = build(name === "fields" ? "fields" : "parallel", bench.sizes, point.nodes, point.rounds);
        want = expectedPoint(name, point);
        label = name === "fields" ? "fields" : "parallel";
    } else {
        throw new Error(USAGE);
    }
    const stats: Stats = sync(label, want, graph.step, bench.timing, fixed);
    graph.dispose();
    process.stdout.write(JSON.stringify(stats));
}

function version(): string {
    const path: string = createRequire(import.meta.url).resolve(`${PACKAGE}/package.json`);
    const manifest: unknown = JSON.parse(readFileSync(path, "utf-8"));
    const found: unknown = typeof manifest === "object" && manifest !== null ? Reflect.get(manifest, "version") : null;
    if (typeof found !== "string") {
        throw new Error(`${path}: no version`);
    }
    return found;
}

/** Checks that this runner knows every case and series point lithia-bench has, and its own arithmetic. */
function check(bench: Bench): void {
    selfTest();
    bench.cases.forEach((c: Case): void => {
        expected(c.name, bench.sizes)(1);
    });
    bench.series.forEach((s: Series): void => {
        s.points.forEach((p: Point): void => {
            expectedPoint(s.name, p)(1);
        });
    });
    const points: number = bench.series.reduce((n: number, s: Series): number => n + s.points.length, 0);
    console.log(`solid: ${bench.cases.length} cases and ${points} series points known`);
}

function main(args: readonly string[]): void {
    const known: Set<string> = new Set<string>(["--out", "--only", "--case", "--fixed", "--one", "--check"]);
    const unknown: string | undefined = args.find((a: string): boolean => a.startsWith("--") && !known.has(a));
    if (unknown !== undefined) {
        throw new Error(`unknown option ${unknown}\n${USAGE}`);
    }
    const fixedFlag: string | null = flag(args, "--fixed");
    const fixed: number | null = fixedFlag === null ? null : Number(fixedFlag);
    if (fixed !== null && !(Number.isSafeInteger(fixed) && fixed > 0)) {
        throw new Error("--fixed takes a number");
    }
    const bench: Bench = read();
    if (args.includes("--check")) {
        check(bench);
        return;
    }
    const at: number = args.indexOf("--one");
    if (at >= 0) {
        one(bench, args.slice(at + 1), fixed);
        return;
    }
    const only: string | null = flag(args, "--only");
    if (only !== null && only !== NAME) {
        return;
    }
    selfTest();
    const chosen: string | null = flag(args, "--case");
    const out: string = resolve(flag(args, "--out") ?? join(ROOT, "docs/comparative"));
    const env: Json = environment(fixed);
    const cases: Json[] = bench.cases
        .filter((c: Case): boolean => chosen === null || chosen === c.name)
        .map((c: Case): Json => {
            const stats: Stats = measured(["case", c.name], fixed);
            report(c.name, stats);
            return { name: c.name, what: c.what, stats: timings(stats) };
        });
    const lines: Json[] = bench.series
        .filter((s: Series): boolean => chosen === null || chosen === s.name)
        .map((s: Series): Json => {
            const points: Json[] = s.points.map((p: Point, k: number): Json => {
                const stats: Stats = measured(["point", s.name, `${k}`], fixed);
                report(`${s.name} ${p.x}`, stats);
                return { x: p.x, nodes: p.nodes, rounds: p.rounds, stats: timings(stats) };
            });
            return { name: s.name, what: s.what, axis: s.axis, points };
        });
    const document: Json = {
        schema: 2,
        library: NAME,
        package: PACKAGE,
        version: version(),
        api: API,
        how: HOW,
        environment: env,
        cases,
        series: lines,
    };
    const dir: string = join(out, NAME);
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, `${system()}.json`), `${serialize(document, "")}\n`, "utf-8");
}

main(process.argv.slice(2));
