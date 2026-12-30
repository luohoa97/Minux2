// SHA-256 with the instructions that CPUs have for it. They only use the SSE registers, which
// the kernel keeps for each thread. See `lib.rs` for why this is C.

typedef int words __attribute__((vector_size(16), aligned(16)));
typedef int loose_words __attribute__((vector_size(16), aligned(1), may_alias));
typedef char bytes __attribute__((vector_size(16)));

#define WITH_SHA __attribute__((target("sha,ssse3,sse4.1")))

static const words ROUNDS[16] = {
    {0x428a2f98, 0x71374491, (int)0xb5c0fbcf, (int)0xe9b5dba5},
    {0x3956c25b, 0x59f111f1, (int)0x923f82a4, (int)0xab1c5ed5},
    {(int)0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3},
    {0x72be5d74, (int)0x80deb1fe, (int)0x9bdc06a7, (int)0xc19bf174},
    {(int)0xe49b69c1, (int)0xefbe4786, 0x0fc19dc6, 0x240ca1cc},
    {0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da},
    {(int)0x983e5152, (int)0xa831c66d, (int)0xb00327c8, (int)0xbf597fc7},
    {(int)0xc6e00bf3, (int)0xd5a79147, 0x06ca6351, 0x14292967},
    {0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13},
    {0x650a7354, 0x766a0abb, (int)0x81c2c92e, (int)0x92722c85},
    {(int)0xa2bfe8a1, (int)0xa81a664b, (int)0xc24b8b70, (int)0xc76c51a3},
    {(int)0xd192e819, (int)0xd6990624, (int)0xf40e3585, 0x106aa070},
    {0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5},
    {0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3},
    {0x748f82ee, 0x78a5636f, (int)0x84c87814, (int)0x8cc70208},
    {(int)0x90befffa, (int)0xa4506ceb, (int)0xbef9a3f7, (int)0xc67178f2},
};

// Whether the CPU has all that this needs.
int minux_sha256_works(void) {
    unsigned a = 0, b, c = 0, d;
    __asm__("cpuid" : "+a"(a), "=b"(b), "+c"(c), "=d"(d));
    if (a < 7) {
        return 0;
    }
    a = 1, c = 0;
    __asm__("cpuid" : "+a"(a), "=b"(b), "+c"(c), "=d"(d));
    // SSSE3 and SSE4.1.
    if (!(c >> 9 & 1) || !(c >> 19 & 1)) {
        return 0;
    }
    a = 7, c = 0;
    __asm__("cpuid" : "+a"(a), "=b"(b), "+c"(c), "=d"(d));
    return b >> 29 & 1;
}

// Adds blocks of 64 bytes to a hash.
WITH_SHA void minux_sha256_add(unsigned state[8], const unsigned char *data,
                               unsigned long count) {
    const bytes swap = {3, 2, 1, 0, 7, 6, 5, 4, 11, 10, 9, 8, 15, 14, 13, 12};
    words first = *(const loose_words *)state;
    words second = *(const loose_words *)(state + 4);
    // The instructions want the words A, B, E and F together, and C, D, G and H.
    words abef = __builtin_shufflevector(second, first, 1, 0, 5, 4);
    words cdgh = __builtin_shufflevector(second, first, 3, 2, 7, 6);
    for (; count; count--, data += 64) {
        const words old_abef = abef, old_cdgh = cdgh;
        words w[4];
        for (int i = 0; i < 4; i++) {
            bytes raw = (bytes)((const loose_words *)data)[i];
            w[i] = (words)__builtin_ia32_pshufb128(raw, swap);
        }
#pragma clang loop unroll(full)
        for (int i = 0; i < 16; i++) {
            words now = w[i % 4];
            if (i >= 4) {
                words before = w[(i + 3) % 4];
                words middle = __builtin_shufflevector(w[(i + 2) % 4], before, 1, 2, 3, 4);
                now = __builtin_ia32_sha256msg1(now, w[(i + 1) % 4]) + middle;
                now = __builtin_ia32_sha256msg2(now, before);
                w[i % 4] = now;
            }
            words sum = now + ROUNDS[i];
            cdgh = __builtin_ia32_sha256rnds2(cdgh, abef, sum);
            sum = __builtin_shufflevector(sum, sum, 2, 3, 0, 0);
            abef = __builtin_ia32_sha256rnds2(abef, cdgh, sum);
        }
        abef += old_abef;
        cdgh += old_cdgh;
    }
    *(loose_words *)state = __builtin_shufflevector(abef, cdgh, 3, 2, 7, 6);
    *(loose_words *)(state + 4) = __builtin_shufflevector(abef, cdgh, 1, 0, 5, 4);
}
