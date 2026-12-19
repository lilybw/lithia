// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// The cases' 64-bit values on doubles. `work`'s xorshift and the parallel sums wrap at 2^64, so they run
// on two 32-bit halves: integer operations V8 compiles to machine words, where BigInt would allocate
// on every operation and time the allocator instead of the library. Every other value a case computes
// stays an exact integer far below 2^53, so plain numbers compute it as u64 does.

const HALF: number = 4294967296;

/** A u64 as its high and low 32 bits, each in 0..2^32. */
export class U64 {
    readonly hi: number;
    readonly lo: number;

    constructor(hi: number, lo: number) {
        this.hi = hi;
        this.lo = lo;
    }

    /** The value as a decimal string. */
    toString(): string {
        return ((BigInt(this.hi) << 32n) | BigInt(this.lo)).toString();
    }
}

/** `rounds` of the 64-bit xorshift on `seed | 1`, as lithia-bench's `cases::work`; `seed` below 2^53. */
export function work(seed: number, rounds: number): U64 {
    let hi: number = (seed / HALF) | 0;
    let lo: number = seed | 1;
    for (let r: number = 0; r < rounds; r++) {
        // h ^= h << 13
        hi ^= (hi << 13) | (lo >>> 19);
        lo ^= lo << 13;
        // h ^= h >> 7
        lo ^= (lo >>> 7) | (hi << 25);
        hi ^= hi >>> 7;
        // h ^= h << 17
        hi ^= (hi << 17) | (lo >>> 15);
        lo ^= lo << 17;
    }
    return new U64(hi >>> 0, lo >>> 0);
}

/** The u64 that a sum `hi` of high halves and a sum `lo` of low halves wrap to; both below 2^53. */
export function wrap(hi: number, lo: number): U64 {
    return new U64((hi + Math.floor(lo / HALF)) >>> 0, lo >>> 0);
}

/** Whether `a` and `b` are the same u64. */
export function same(a: U64, b: U64): boolean {
    return a.hi === b.hi && a.lo === b.lo;
}

/** `work` on BigInt, the reference the halves are checked against. */
function reference(seed: bigint, rounds: number): bigint {
    const mask: bigint = (1n << 64n) - 1n;
    let h: bigint = seed | 1n;
    for (let r: number = 0; r < rounds; r++) {
        h ^= (h << 13n) & mask;
        h ^= h >> 7n;
        h ^= (h << 17n) & mask;
    }
    return h;
}

/** Throws unless `work` on halves equals `work` on BigInt for seeds across the range a run reaches. */
export function selfTest(): void {
    const seeds: number[] = [0, 1, 2, 0x7fffffff, 0xffffffff, HALF, HALF + 1, 123_456_789_012, Number.MAX_SAFE_INTEGER];
    const rounds: number[] = [0, 1, 2, 3, 64, 1_000, 20_000];
    for (let s: number = 0; s < seeds.length; s++) {
        for (let r: number = 0; r < rounds.length; r++) {
            const seed: number = seeds[s]!;
            const n: number = rounds[r]!;
            const got: string = work(seed, n).toString();
            const want: string = reference(BigInt(seed), n).toString();
            if (got !== want) {
                throw new Error(`work(${seed}, ${n}) on 32-bit halves gave ${got}, on BigInt ${want}`);
            }
        }
    }
}
