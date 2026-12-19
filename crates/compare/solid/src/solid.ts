// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Each case's graph in Solid 2.0's own primitives: `createSignal`, `createMemo` and `createRoot`, a store
// as `createStore` of an array read by index, and in `cell-outputs` a `createProjection`, the derived
// store whose readers rerun only for the fields that changed. Solid batches writes: a write is applied,
// and the memos it reaches recomputed, by `flush()`, so each step writes inside `flush(fn)`, which
// drains synchronously when `fn` returns, and then reads every leaf.

import { createMemo, createProjection, createRoot, createSignal, createStore, flush } from "@solidjs/signals";
import type { Accessor, Setter, StoreSetter } from "@solidjs/signals";
import type { Observed, Sizes } from "./cases.ts";
import { cut, output } from "./cases.ts";
import { U64, work, wrap } from "./u64.ts";

type Memo = Accessor<number>;

/** One iteration: write for iteration `i`, then return what the leaves observe. */
export type Step = (i: number) => Observed;

/** A case's graph, built in a root: its step, and the disposal of the root. */
export interface Graph {
    readonly step: Step;
    readonly dispose: () => void;
}

/** A memo of `source + k`. */
function follow(source: Accessor<number>, k: number): Memo {
    return createMemo((): number => source() + k);
}

function chain(from: Memo, length: number): Memo {
    let tail: Memo = from;
    for (let n: number = 0; n < length; n++) {
        const prev: Memo = tail;
        tail = createMemo((): number => prev() + 1);
    }
    return tail;
}

/** One diamond below `a`: `b = a + 1`, `c = 2a`, and the returned `b + c`. */
function diamondBelow(a: Accessor<number>): Memo {
    const b: Memo = createMemo((): number => a() + 1);
    const c: Memo = createMemo((): number => a() * 2);
    return createMemo((): number => b() + c());
}

function sum(nodes: readonly Memo[]): number {
    let total: number = 0;
    for (let k: number = 0; k < nodes.length; k++) {
        total += nodes[k]!();
    }
    return total;
}

/** `readers` memos for each of `reads`, the `r`-th reading it plus `r`. */
function readers(reads: readonly (() => number)[], count: number): Memo[] {
    const nodes: Memo[] = [];
    for (let f: number = 0; f < reads.length; f++) {
        const read: () => number = reads[f]!;
        for (let r: number = 0; r < count; r++) {
            nodes.push(createMemo((): number => read() + r));
        }
    }
    return nodes;
}

/** A reader of field `f` of a store or projection. */
function field(store: readonly number[], f: number): () => number {
    return (): number => store[f]!;
}

function fields(store: readonly number[], n: number): (() => number)[] {
    return Array.from({ length: n }, (_: unknown, f: number): (() => number) => field(store, f));
}

/** A store of `n` fields and `count` readers per field; a write sets field `i % n`. */
function store(n: number, count: number): Step {
    const [state, set]: [number[], StoreSetter<number[]>] = createStore<number[]>(new Array<number>(n).fill(0));
    const nodes: Memo[] = readers(fields(state, n), count);
    return (i: number): Observed => {
        const slot: number = i % n;
        flush((): void => {
            set((draft: number[]): void => {
                draft[slot] = i;
            });
        });
        return sum(nodes);
    };
}

/** `width` memos that each do `rounds` of work on `source`, summed wrapping. */
function parallel(source: Accessor<number>, set: Setter<number>, width: number, rounds: number): Step {
    const nodes: Accessor<U64>[] = [];
    for (let k: number = 0; k < width; k++) {
        nodes.push(createMemo((): U64 => work(source() + k, rounds)));
    }
    return (i: number): Observed => {
        flush((): void => {
            set(i);
        });
        let hi: number = 0;
        let lo: number = 0;
        for (let k: number = 0; k < nodes.length; k++) {
            const v: U64 = nodes[k]!();
            hi += v.hi;
            lo += v.lo;
        }
        return wrap(hi, lo);
    };
}

/** A step that writes `source` and reads `tail`. */
function through(set: Setter<number>, tail: Memo): Step {
    return (i: number): Observed => {
        flush((): void => {
            set(i);
        });
        return tail();
    };
}

function graph(name: string, s: Sizes, width: number, rounds: number): Step {
    const [source, set]: [Accessor<number>, Setter<number>] = createSignal<number>(0);
    switch (name) {
        case "deep":
            return through(set, chain(follow(source, 1), s.deep - 1));
        case "broad": {
            const leaves: Memo[] = Array.from({ length: s.broad }, (_: unknown, k: number): Memo => follow(source, k));
            return (i: number): Observed => {
                flush((): void => {
                    set(i);
                });
                return sum(leaves);
            };
        }
        case "diamonds": {
            let tail: Memo = diamondBelow(source);
            for (let d: number = 1; d < s.diamonds; d++) {
                tail = diamondBelow(tail);
            }
            return through(set, tail);
        }
        case "tree": {
            const sources: [Accessor<number>, Setter<number>][] = Array.from(
                { length: s.tree },
                (): [Accessor<number>, Setter<number>] => createSignal<number>(0),
            );
            let level: Memo[] = sources.map((pair: [Accessor<number>, Setter<number>]): Memo => pair[0]);
            while (level.length > 1) {
                const below: Memo[] = level;
                level = Array.from({ length: below.length / 2 }, (_: unknown, k: number): Memo => {
                    const x: Memo = below[2 * k]!;
                    const y: Memo = below[2 * k + 1]!;
                    return createMemo((): number => x() + y());
                });
            }
            const root: Memo = level[0]!;
            return (i: number): Observed => {
                const write: Setter<number> = sources[i % s.tree]![1];
                flush((): void => {
                    write(i);
                });
                return root();
            };
        }
        case "avoidable":
            return through(set, chain(createMemo((): number => cut(source())), s.deep));
        case "create":
            return (i: number): Observed => {
                let seen: number = 0;
                createRoot((dispose: () => void): void => {
                    const [fresh]: [Accessor<number>, Setter<number>] = createSignal<number>(i);
                    seen = chain(follow(fresh, 1), s.create - 1)();
                    dispose();
                });
                return seen;
            };
        case "store":
        case "store-outputs":
            return store(s.fields, s.readers);
        case "fields":
            return store(width, 1);
        case "store-all": {
            const [state, setState]: [number[], StoreSetter<number[]>] = createStore<number[]>(
                new Array<number>(s.fields).fill(0),
            );
            const nodes: Memo[] = readers(fields(state, s.fields), s.readers);
            return (i: number): Observed => {
                flush((): void => {
                    setState((draft: number[]): void => {
                        for (let f: number = 0; f < s.fields; f++) {
                            draft[f] = i + f;
                        }
                    });
                });
                return sum(nodes);
            };
        }
        case "store-split": {
            const sources: [Accessor<number>, Setter<number>][] = Array.from(
                { length: s.fields },
                (): [Accessor<number>, Setter<number>] => createSignal<number>(0),
            );
            const nodes: Memo[] = readers(
                sources.map((pair: [Accessor<number>, Setter<number>]): (() => number) => pair[0]),
                s.readers,
            );
            return (i: number): Observed => {
                const write: Setter<number> = sources[i % s.fields]![1];
                flush((): void => {
                    write(i);
                });
                return sum(nodes);
            };
        }
        case "store-projections": {
            // The fields in one plain signal, replaced by a copy with one field changed, as signals expect.
            const [plain, setPlain]: [Accessor<readonly number[]>, Setter<readonly number[]>] = createSignal<
                readonly number[]
            >(new Array<number>(s.fields).fill(0));
            const projections: Memo[] = Array.from(
                { length: s.fields },
                (_: unknown, f: number): Memo => createMemo((): number => plain()[f]!),
            );
            const nodes: Memo[] = readers(projections, s.readers);
            return (i: number): Observed => {
                const slot: number = i % s.fields;
                flush((): void => {
                    setPlain((v: readonly number[]): readonly number[] => v.with(slot, i));
                });
                return sum(nodes);
            };
        }
        case "store-create":
            return (i: number): Observed => {
                let seen: number = 0;
                createRoot((dispose: () => void): void => {
                    const [state]: [number[], StoreSetter<number[]>] = createStore<number[]>(
                        Array.from({ length: s.fields }, (_: unknown, f: number): number => i + f),
                    );
                    seen = sum(readers(fields(state, s.fields), s.readers));
                    dispose();
                });
                return seen;
            };
        case "cell": {
            const cell: Accessor<number[]> = createMemo((): number[] => {
                const x: number = source();
                return Array.from({ length: s.fields }, (_: unknown, f: number): number => output(x, s.fields, f));
            });
            const outputs: Memo[] = Array.from(
                { length: s.fields },
                (_: unknown, f: number): Memo => createMemo((): number => cell()[f]!),
            );
            const nodes: Memo[] = readers(outputs, s.readers);
            return (i: number): Observed => {
                flush((): void => {
                    set(i);
                });
                return sum(nodes);
            };
        }
        case "cell-outputs": {
            const outputs: number[] = createProjection<number[]>(
                (draft: number[]): void => {
                    const x: number = source();
                    for (let f: number = 0; f < s.fields; f++) {
                        draft[f] = output(x, s.fields, f);
                    }
                },
                new Array<number>(s.fields).fill(0),
            );
            const nodes: Memo[] = readers(fields(outputs, s.fields), s.readers);
            return (i: number): Observed => {
                flush((): void => {
                    set(i);
                });
                return sum(nodes);
            };
        }
        case "parallel":
            return parallel(source, set, width, rounds);
        default:
            throw new Error(`no case ${name}`);
    }
}

/** Builds case `name`'s graph in a root and settles it; `width` and `rounds` size `parallel` and the series. */
export function build(name: string, s: Sizes, width: number, rounds: number): Graph {
    const built: Graph = createRoot((dispose: () => void): Graph => ({ step: graph(name, s, width, rounds), dispose }));
    flush();
    return built;
}
