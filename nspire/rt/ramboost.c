/* RAM Boost built into the game (from nspire-control/src/ramboost.c).
 *
 * The OS's malloc (and so Ndless's, and Rust's allocator through it) takes
 * memory from one Nucleus pool, PSMEM. The OS has more pools (system, file
 * system, Wi-Fi, USB, SDIO) whose free space no program can reach. While the
 * game runs, the OS's malloc and realloc are hooked: when PSMEM has no block
 * big enough, the block comes from one of those pools instead, always leaving
 * a quarter (at least 32 KB) of each free so the OS keeps working. free()
 * needs nothing: the OS's free hands any Nucleus block back to its own pool.
 *
 * Installed when the program starts (hn_ramboost_start), removed when it ends
 * (hn_ramboost_stop): the hooks live in this program's memory. Left alone
 * when Nspire Control's resident RAM Boost (or anything else) already hooks
 * malloc. CX II with OS 5.2 / 5.3 only; elsewhere it stays off. */
#include <os.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define LDR_PC 0xE51FF004u   /* ldr pc, [pc, #-4] */
#define HOOK_MAGIC 0x3244454Cu
#define RB_MAGIC 0x31534252u
#define DM_ID 0x44594E41u    /* 'DYNA' */
#define MAX_DONORS 12

/* per build: 5.2 non-CAS, -T, CAS; 5.3 non-CAS, -T, CAS (Ndless's idc symbols) */
static const uint32_t A_MALLOC[6] = {0x104750B8, 0x104756C8, 0x10475F98, 0x1047D8A8, 0x1047E048, 0x1047E988};
static const uint32_t A_REALLOC[6] = {0x1047513C, 0x1047574C, 0x1047601C, 0x1047D92C, 0x1047E0CC, 0x1047EA0C};
static const uint32_t A_FREE[6] = {0x10475080, 0x10475690, 0x10475F60, 0x1047D870, 0x1047E010, 0x1047E950};
static const uint32_t A_DMC_ALLOC[6] = {0x10395598, 0x10395BA4, 0x10396474, 0x1039DD84, 0x1039E52C, 0x1039EE60};

/* ------------------------------------------------------------- the hooks (hook.h) */

typedef struct {
    uint32_t ldr_pc, target, magic;
    void *state;
} hook_thunk;

typedef struct {
    uint32_t addr;
    uint32_t saved[2];
    uint32_t tramp[8];
    hook_thunk thunk;
} hook_t;

static int pc_relative(uint32_t ins) {
    if (ins >> 28 == 0xF) return 1;
    if ((ins & 0x0E000000) == 0x0A000000) return 1;
    uint32_t rn = (ins >> 16) & 0xF, rd = (ins >> 12) & 0xF, rm = ins & 0xF;
    switch ((ins >> 26) & 3) {
    case 0:
        if ((ins & 0x0FFFFFF0) == 0x012FFF10) return rm == 15;
        if (rn == 15 || rd == 15) return 1;
        return !(ins & (1u << 25)) && rm == 15;
    case 1: return rn == 15 || rd == 15;
    case 2: return rn == 15 || ((ins & (1u << 20)) && (ins & 0x8000));
    default: return 1;
    }
}

static int ldr_literal(uint32_t ins) {
    return (ins & 0x0F7F0000) == 0x051F0000 && (ins >> 28) != 0xF && ((ins >> 12) & 0xF) != 15;
}

static void *hook_install(hook_t *h, uint32_t addr, void *fn, void *state) {
    volatile uint32_t *code = (volatile uint32_t *)addr;
    uint32_t w[2] = {code[0], code[1]};
    for (int i = 0; i < 4; i++)
        if (code[i] == LDR_PC) return 0;
    uint32_t *t = h->tramp;
    int lit = 6;
    for (int i = 0; i < 2; i++) {
        if (ldr_literal(w[i])) {
            uint32_t imm = w[i] & 0xFFF;
            uint32_t src = addr + 4 * i + 8 + ((w[i] & (1u << 23)) ? imm : -imm);
            t[lit] = *(volatile uint32_t *)src;
            t[i] = (w[i] & 0xFFFFF000u) | (1u << 23) | (uint32_t)((lit - i - 2) * 4);
            lit++;
        } else if (pc_relative(w[i])) {
            return 0;
        } else {
            t[i] = w[i];
        }
    }
    t[2] = LDR_PC;
    t[3] = addr + 8;
    h->thunk = (hook_thunk){LDR_PC, (uint32_t)fn, HOOK_MAGIC, state};
    h->saved[0] = w[0];
    h->saved[1] = w[1];
    h->addr = addr;
    clear_cache();
    /* Ndless runs programs with interrupts off: no OS task runs in between */
    code[1] = (uint32_t)&h->thunk;
    code[0] = LDR_PC;
    clear_cache();
    return h->tramp;
}

static void hook_remove(hook_t *h) {
    if (!h->addr) return;
    volatile uint32_t *code = (volatile uint32_t *)h->addr;
    code[0] = h->saved[0];
    code[1] = h->saved[1];
    h->addr = 0;
    clear_cache();
}

/* ------------------------------------------------------------- OS and memory */

static int os_slot(void) {
    static unsigned ids[64];
    for (int i = 0; i < 64; i++) ids[i] = (unsigned)i;
    const unsigned v = nl_osvalue(ids, 64);
    if (v >= 34 && v <= 36) return (int)v - 34;
    if (v >= 39 && v <= 41) return (int)v - 36;
    return -1;
}

/* the MMU's tables: is this page mapped? */
static int mem_mapped(uint32_t va) {
    uint32_t ttb;
    __asm volatile("mrc p15, 0, %0, c2, c0, 0" : "=r"(ttb));
    const uint32_t d = ((volatile uint32_t *)(ttb & ~0x3FFFu))[va >> 20];
    switch (d & 3) {
        case 2: return 1;
        case 1: return (((volatile uint32_t *)(d & ~0x3FFu))[(va >> 12) & 0xFF] & 3) != 0;
        case 3: return (((volatile uint32_t *)(d & ~0xFFFu))[(va >> 10) & 0x3FF] & 3) != 0;
        default: return 0;
    }
}

/* The MMU's cache bits for a page: 2 = cacheable (C), 1 = bufferable (B).
 * Memory without C is read straight from SDRAM every time: far slower. */
static int mem_cached(uint32_t va) {
    uint32_t ttb;
    __asm volatile("mrc p15, 0, %0, c2, c0, 0" : "=r"(ttb));
    const uint32_t d = ((volatile uint32_t *)(ttb & ~0x3FFFu))[va >> 20];
    uint32_t e;
    switch (d & 3) {
        case 2: e = d; break;
        case 1: e = ((volatile uint32_t *)(d & ~0x3FFu))[(va >> 12) & 0xFF]; break;
        case 3: e = ((volatile uint32_t *)(d & ~0xFFFu))[(va >> 10) & 0x3FF]; break;
        default: return -1;
    }
    return (int)((e >> 2) & 3);
}

/* Nucleus DM_PCB: id +20, name +24, size +36, available +44 */
static uint32_t pool_free(uint32_t pcb) { return ((volatile uint32_t *)pcb)[11]; }
static uint32_t pool_size(uint32_t pcb) { return ((volatile uint32_t *)pcb)[9]; }

static struct {
    uint32_t magic;
    hook_t hooks[3];
    int on, ndonors;
    uint32_t donors[MAX_DONORS];
    uint32_t lent_calls, lent_bytes;
} RB;

static void *(*o_malloc)(size_t);
static void *(*o_realloc)(void *, size_t);
static void (*os_free)(void *);
static int (*dmc_alloc)(uint32_t pool, void **out, uint32_t size, uint32_t suspend);

static void *from_donors(size_t size) {
    if (!RB.on || !size || size > 0x2000000u) return NULL;
    for (int i = 0; i < RB.ndonors; i++) {
        const uint32_t pcb = RB.donors[i], sz = pool_size(pcb), fr = pool_free(pcb);
        uint32_t keep = sz / 4;
        if (keep < 32768) keep = 32768;
        if (fr < keep || fr - keep < size + 64) continue;
        void *p = NULL;
        if (dmc_alloc(pcb, &p, (uint32_t)size, 0 /* NU_NO_SUSPEND */) == 0 && p) {
            RB.lent_calls++;
            RB.lent_bytes += (uint32_t)size;
            return p;
        }
    }
    return NULL;
}

static void *h_malloc(size_t size) {
    void *p = o_malloc(size);
    return p ? p : from_donors(size);
}

static void *h_realloc(void *old, size_t size) {
    void *p = o_realloc(old, size);
    if (p || !size) return p;
    if (!old) return h_malloc(size);
    /* grow by moving into a donor pool; the old size isn't known for every
     * allocator, so `size` bytes are copied (only read, only mapped pages) */
    void *q = from_donors(size);
    if (!q) return NULL;
    size_t n = size;
    while (n && !mem_mapped(((uint32_t)old + n - 1) & ~0xFFFu)) n = n > 4096 ? n - 4096 : 0;
    memcpy(q, old, n);
    os_free(old);
    return q;
}

static int name_ok(const char *n) {
    int len = 0;
    while (len < 8 && n[len]) {
        if (n[len] < 32 || n[len] > 126) return 0;
        len++;
    }
    return len >= 2;
}

/* the pools the OS rarely needs while a program runs (not PSMEM itself, not
 * the uncached or screen ones) */
static int donor(const char *n) {
    static const char *const yes[] = {"NNMEM", "WLANMEM", "SDIOMEM", "jUSB00", "jUSB01", "SYSMEM", "FSMEM"};
    for (unsigned i = 0; i < sizeof yes / sizeof yes[0]; i++)
        if (!strncmp(n, yes[i], 8)) return 1;
    return 0;
}

static void find_donors(void) {
    RB.ndonors = 0;
    for (uint32_t page = 0x11000000u; page < 0x14000000u && RB.ndonors < MAX_DONORS; page += 0x1000) {
        if (!mem_mapped(page)) continue;
        for (uint32_t a = page + 12; a + 32 < page + 0x1000; a += 4) {
            if (*(volatile uint32_t *)a != DM_ID) continue;
            const char *nm = (const char *)(a + 4);
            const uint32_t *w = (const uint32_t *)(a - 12);
            if (!name_ok(nm) || !w[7] || w[9] > w[7] || w[7] > 0x4000000u) continue;
            /* only pools in cached memory: jUSB00 is uncached (DMA), and a
             * program's data there runs several times slower on the calculator */
            const uint32_t start = ((volatile uint32_t *)(a - 20))[8];
            if (donor(nm) && mem_cached(start) == 3) RB.donors[RB.ndonors++] = a - 20;
        }
    }
}

static char status[96] = "RAM Boost: off";
/* each donor pool: name, start, KB, cache bits; and the heap's own (log) */
static char pools[512];

static void describe_pools(void) {
    int n = 0;
    void *probe = o_malloc ? o_malloc(64) : malloc(64);
    n += snprintf(pools + n, sizeof pools - n, "heap %p cache %d;", probe, probe ? mem_cached((uint32_t)probe) : -9);
    if (probe) free(probe);
    for (int i = 0; i < RB.ndonors && n < (int)sizeof pools - 40; i++) {
        const uint32_t pcb = RB.donors[i];
        const char *name = (const char *)(pcb + 24);
        const uint32_t start = ((volatile uint32_t *)pcb)[8];
        n += snprintf(pools + n, sizeof pools - n, " %.8s %08lx %luK c%d", name, (unsigned long)start, (unsigned long)(pool_size(pcb) >> 10), mem_cached(start));
    }
}

/* For the log: the donor pools and whether their memory is cached. */
const char *hn_ramboost_pools(void) {
    return pools;
}

/* Already hooked (Nspire Control's resident RAM Boost, or another program)? */
static int hooked(uint32_t addr) {
    const volatile uint32_t *c = (const volatile uint32_t *)addr;
    for (int k = 0; k < 4; k++)
        if (c[k] == LDR_PC) return 1;
    return 0;
}

void hn_ramboost_start(void) {
    const int slot = os_slot();
    if (slot < 0) {
        snprintf(status, sizeof status, "RAM Boost: off (not a CX II with OS 5.2/5.3)");
        return;
    }
    if (hooked(A_MALLOC[slot]) || hooked(A_REALLOC[slot])) {
        snprintf(status, sizeof status, "RAM Boost: already running (resident)");
        return;
    }
    find_donors();
    describe_pools();
    if (!RB.ndonors) {
        snprintf(status, sizeof status, "RAM Boost: off (no OS pools found)");
        return;
    }
    dmc_alloc = (int (*)(uint32_t, void **, uint32_t, uint32_t))A_DMC_ALLOC[slot];
    os_free = (void (*)(void *))A_FREE[slot];
    RB.magic = RB_MAGIC;
    RB.on = 1;
    o_malloc = hook_install(&RB.hooks[0], A_MALLOC[slot], (void *)h_malloc, &RB);
    o_realloc = hook_install(&RB.hooks[1], A_REALLOC[slot], (void *)h_realloc, &RB);
    if (!o_malloc || !o_realloc) {
        hook_remove(&RB.hooks[0]);
        hook_remove(&RB.hooks[1]);
        RB.on = 0;
        snprintf(status, sizeof status, "RAM Boost: off (this OS's malloc isn't as expected)");
        return;
    }
    uint32_t extra = 0;
    for (int i = 0; i < RB.ndonors; i++) {
        const uint32_t sz = pool_size(RB.donors[i]), fr = pool_free(RB.donors[i]);
        uint32_t keep = sz / 4;
        if (keep < 32768) keep = 32768;
        if (fr > keep) extra += fr - keep;
    }
    snprintf(status, sizeof status, "RAM Boost: on, %d OS pools, %lu KB extra", RB.ndonors, (unsigned long)(extra >> 10));
}

/* The hooks out again (the lent blocks stay valid: free returns them to their pool). */
void hn_ramboost_stop(void) {
    RB.on = 0;
    hook_remove(&RB.hooks[0]);
    hook_remove(&RB.hooks[1]);
}

/* For the log: on or not, and what it lent. */
const char *hn_ramboost_status(void) {
    static char line[160];
    if (RB.on)
        snprintf(line, sizeof line, "%s; lent %lu blocks, %lu KB", status, (unsigned long)RB.lent_calls, (unsigned long)(RB.lent_bytes >> 10));
    else
        snprintf(line, sizeof line, "%s", status);
    return line;
}
