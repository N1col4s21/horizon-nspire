/* ndless_rt.c: what Rust's std needs from the OS and Ndless doesn't have.
 *
 * The calculator has one core and Ndless runs a program with interrupts off,
 * so nothing can preempt us: atomics are plain loads and stores, and a
 * "thread" runs to completion inside pthread_create (fork/join code such as
 * std::thread::scope works; a thread that waits on its parent cannot).
 * Each such thread gets its own thread-local key table, so thread_local!
 * values of the parent survive a child.
 */
#include <stdint.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <time.h>
#include <sys/types.h>

/* ---- atomics (GCC/LLVM __atomic libcalls) -------------------------------- */

#define ATOMICS(N, T)                                                              \
    T hn_atomic_load_##N(const volatile T *p, int o) __asm__("__atomic_load_" #N);  \
    T hn_atomic_load_##N(const volatile T *p, int o) { (void)o; return *p; }        \
    void hn_atomic_store_##N(volatile T *p, T v, int o) __asm__("__atomic_store_" #N); \
    void hn_atomic_store_##N(volatile T *p, T v, int o) { (void)o; *p = v; }        \
    T hn_atomic_exchange_##N(volatile T *p, T v, int o) __asm__("__atomic_exchange_" #N); \
    T hn_atomic_exchange_##N(volatile T *p, T v, int o) { (void)o; T r = *p; *p = v; return r; } \
    bool hn_atomic_cas_##N(volatile T *p, T *e, T d, bool w, int s, int f) __asm__("__atomic_compare_exchange_" #N); \
    bool hn_atomic_cas_##N(volatile T *p, T *e, T d, bool w, int s, int f) {        \
        (void)w; (void)s; (void)f;                                                  \
        if (*p == *e) { *p = d; return true; }                                      \
        *e = *p; return false;                                                      \
    }                                                                               \
    ATOMIC_RMW(N, T, add, +) ATOMIC_RMW(N, T, sub, -) ATOMIC_RMW(N, T, and, &)      \
    ATOMIC_RMW(N, T, or, |) ATOMIC_RMW(N, T, xor, ^)                                \
    T hn_atomic_fetch_nand_##N(volatile T *p, T v, int o) __asm__("__atomic_fetch_nand_" #N); \
    T hn_atomic_fetch_nand_##N(volatile T *p, T v, int o) { (void)o; T r = *p; *p = ~(r & v); return r; }

#define ATOMIC_RMW(N, T, NAME, OP)                                                 \
    T hn_atomic_fetch_##NAME##_##N(volatile T *p, T v, int o) __asm__("__atomic_fetch_" #NAME "_" #N); \
    T hn_atomic_fetch_##NAME##_##N(volatile T *p, T v, int o) { (void)o; T r = *p; *p = r OP v; return r; }

ATOMICS(1, uint8_t)
ATOMICS(2, uint16_t)
ATOMICS(4, uint32_t)
ATOMICS(8, uint64_t)

/* ---- thread-local keys, one table per (synchronous) thread --------------- */

#define HN_KEYS 128
#define HN_DEPTH 16

typedef unsigned int pthread_key_t_;
static void (*key_dtor[HN_KEYS])(void *);
static bool key_used[HN_KEYS];
static void *tls[HN_DEPTH][HN_KEYS];
static int depth; /* 0 = the program's main thread */

int pthread_key_create(pthread_key_t_ *key, void (*dtor)(void *)) {
    for (unsigned i = 1; i < HN_KEYS; i++) { /* key 0 is never handed out */
        if (!key_used[i]) {
            key_used[i] = true;
            key_dtor[i] = dtor;
            for (int d = 0; d < HN_DEPTH; d++) tls[d][i] = NULL;
            *key = i;
            return 0;
        }
    }
    return EAGAIN;
}
int pthread_key_delete(pthread_key_t_ key) {
    if (key == 0 || key >= HN_KEYS) return EINVAL;
    key_used[key] = false;
    return 0;
}
void *pthread_getspecific(pthread_key_t_ key) {
    return key < HN_KEYS ? tls[depth][key] : NULL;
}
int pthread_setspecific(pthread_key_t_ key, const void *v) {
    if (key == 0 || key >= HN_KEYS) return EINVAL;
    tls[depth][key] = (void *)v;
    return 0;
}

static void run_tls_dtors(void) {
    /* POSIX: repeat while destructors set new values, at most 4 rounds */
    for (int round = 0; round < 4; round++) {
        bool any = false;
        for (unsigned i = 1; i < HN_KEYS; i++) {
            void *v = tls[depth][i];
            if (key_used[i] && v && key_dtor[i]) {
                tls[depth][i] = NULL;
                key_dtor[i](v);
                any = true;
            }
        }
        if (!any) break;
    }
}

/* ---- threads -------------------------------------------------------------- */

typedef struct { void *ret; bool done; } hn_thread;
typedef hn_thread *pthread_t_;
typedef struct { size_t stack; } pthread_attr_t_;

int pthread_attr_init(pthread_attr_t_ *a) { a->stack = 0; return 0; }
int pthread_attr_destroy(pthread_attr_t_ *a) { (void)a; return 0; }
int pthread_attr_setstacksize(pthread_attr_t_ *a, size_t s) { a->stack = s; return 0; }

int pthread_create(pthread_t_ *t, const pthread_attr_t_ *a, void *(*fn)(void *), void *arg) {
    (void)a;
    if (depth + 1 >= HN_DEPTH) return EAGAIN;
    hn_thread *th = malloc(sizeof *th);
    if (!th) return EAGAIN;
    depth++;
    memset(tls[depth], 0, sizeof tls[depth]);
    th->ret = fn(arg);
    run_tls_dtors();
    depth--;
    th->done = true;
    *t = th;
    return 0;
}
int pthread_join(pthread_t_ t, void **ret) {
    if (ret) *ret = t->ret;
    free(t);
    return 0;
}
int pthread_detach(pthread_t_ t) { free(t); return 0; }

/* ---- mutexes and condition variables ------------------------------------- */
/* Nobody else can run, so a lock is always free. Waiting on a condition
 * would wait forever: say so instead of hanging the calculator. */

int pthread_mutexattr_init(void *a) { (void)a; return 0; }
int pthread_mutexattr_destroy(void *a) { (void)a; return 0; }
int pthread_mutexattr_settype(void *a, int t) { (void)a; (void)t; return 0; }
int pthread_mutex_init(void *m, const void *a) { (void)m; (void)a; return 0; }
int pthread_mutex_destroy(void *m) { (void)m; return 0; }
int pthread_mutex_lock(void *m) { (void)m; return 0; }
int pthread_mutex_trylock(void *m) { (void)m; return 0; }
int pthread_mutex_unlock(void *m) { (void)m; return 0; }

void hn_fatal(const char *msg);
int pthread_cond_init(void *c, const void *a) { (void)c; (void)a; return 0; }
int pthread_cond_destroy(void *c) { (void)c; return 0; }
int pthread_cond_signal(void *c) { (void)c; return 0; }
int pthread_cond_broadcast(void *c) { (void)c; return 0; }
int pthread_cond_wait(void *c, void *m) {
    (void)c; (void)m;
    hn_fatal("pthread_cond_wait: a thread waited for another thread (single-threaded runtime)");
    return 0;
}
int pthread_cond_timedwait(void *c, void *m, const struct timespec *t) {
    (void)c; (void)m; (void)t;
    return ETIMEDOUT;
}

int sched_yield(void) { return 0; }

/* ---- time ----------------------------------------------------------------- */
/* The 1 Hz RTC is the only trustworthy clock; clock() runs at an unknown
 * rate, so hn_time_calibrate() measures it against the RTC. */

#define RTC_SECONDS (*(volatile uint32_t *)0x90090000)
static uint64_t ns_per_tick = 10000000; /* CLOCKS_PER_SEC=100 until calibrated */
static uint32_t rtc_at_start;

/* clock() stalls on the CX II, so the sub-second clock is the second counter
 * of the SP804 pair at 0x900D0000 (32768 Hz), run free and 32 bits wide while
 * the program runs; hn_timer_stop puts the OS's settings back. Registers:
 * load, value, control, interrupt clear (words). */
#define TIMER2 ((volatile uint32_t *)0x900D0020)
static uint32_t timer_saved[2];
static int timer_on;

static void timer_start(void) {
    if (timer_on) return;
    timer_saved[0] = TIMER2[0];
    timer_saved[1] = TIMER2[2];
    TIMER2[2] = 0;          /* off while it is set up */
    TIMER2[0] = 0xFFFFFFFF; /* load: counts down from the top */
    TIMER2[2] = 0x82;       /* on, 32-bit, free-running, no interrupt, no prescale */
    timer_on = 1;
}
void hn_timer_stop(void) {
    if (!timer_on) return;
    TIMER2[2] = 0;
    TIMER2[0] = timer_saved[0];
    TIMER2[2] = timer_saved[1];
    timer_on = 0;
}
/* timer ticks so far (it counts down) */
static uint32_t timer_ticks(void) { return 0xFFFFFFFFu - TIMER2[1]; }
static int timer_ok;          /* advances at the rate calibration measured */
static uint64_t timer_base;   /* ns the timer clock starts from */
static uint64_t mono_last;    /* the monotonic clock's last answer */
static uint64_t ns_per_tick_q16; /* ns per timer tick, 16.16 */

void hn_time_calibrate(void) {
    rtc_at_start = RTC_SECONDS;
    timer_start();
    /* wait for an RTC edge, then count over 2 seconds; bounded spins */
    uint32_t s0 = RTC_SECONDS;
    for (long i = 0; i < 100000000L && RTC_SECONDS == s0; i++) {}
    uint32_t s1 = RTC_SECONDS;
    if (s1 == s0) return;
    clock_t c1 = clock();
    uint32_t t1 = timer_ticks();
    for (long i = 0; i < 400000000L && RTC_SECONDS - s1 < 2; i++) {}
    if (RTC_SECONDS - s1 < 2) return;
    clock_t c2 = clock();
    uint32_t t2 = timer_ticks();
    if (c2 > c1) ns_per_tick = 2000000000ull / (uint64_t)(c2 - c1);
    /* a timer that runs (anything from 1 kHz up) is the clock */
    if (t2 - t1 > 2000) {
        ns_per_tick_q16 = (2000000000ull << 16) / (uint64_t)(t2 - t1);
        /* carry on from wherever the clock was, never back */
        uint64_t now = ((uint64_t)timer_ticks() * ns_per_tick_q16) >> 16;
        timer_base = mono_last > now ? mono_last - now : 0;
        timer_ok = 1;
    }
}
uint64_t hn_ns_per_tick(void) { return ns_per_tick; }
/* Tests in an emulator: the timer taken to run at `hz` (Firebird's RTC
 * follows the PC's clock while the timer follows emulated time, so the
 * calibration there measures the emulator's speed, not the timer's). */
void hn_time_set_hz(uint32_t hz) {
    if (hz < 1000) return;
    timer_start();
    ns_per_tick_q16 = (1000000000ull << 16) / hz;
    uint64_t now = ((uint64_t)timer_ticks() * ns_per_tick_q16) >> 16;
    timer_base = mono_last > now ? mono_last - now : 0;
    timer_ok = 1;
}

/* The monotonic clock: whole seconds from the RTC, the part of the current
 * second from clock() since the RTC last ticked over (clamped below a
 * second), never going back. clock() alone stalls or wraps after a while;
 * anchored this way a stalled clock() only makes time move in whole seconds. */
static uint32_t mono_rtc;
static clock_t mono_edge;

int clock_gettime(int clk, struct timespec *ts) {
    uint64_t ns;
    if (clk == 1 /* CLOCK_REALTIME on newlib */) {
        ns = (uint64_t)RTC_SECONDS * 1000000000ull;
    } else if (timer_ok) {
        /* the timer, from the program's start; 32 bits at 32 kHz last 36 hours */
        ns = (((uint64_t)timer_ticks() * ns_per_tick_q16) >> 16) + timer_base;
        if (ns < mono_last) ns = mono_last;
        mono_last = ns;
    } else {
        uint32_t rtc = RTC_SECONDS;
        clock_t c = clock();
        if (rtc != mono_rtc) {
            mono_rtc = rtc;
            mono_edge = c;
        }
        uint64_t frac = (uint64_t)(uint32_t)(c - mono_edge) * ns_per_tick;
        if (frac > 999999999ull) frac = 999999999ull;
        ns = (uint64_t)rtc * 1000000000ull + frac;
        if (ns < mono_last) ns = mono_last;
        mono_last = ns;
    }
    ts->tv_sec = (time_t)(ns / 1000000000ull);
    ts->tv_nsec = (long)(ns % 1000000000ull);
    return 0;
}

/* ---- serial port ---------------------------------------------------------- */
/* The PL011 UART at 0x90020000: Firebird prints it (the test harness stamps
 * each line with emulated time); on a real calculator nobody listens. */

#define UART_DR (*(volatile uint32_t *)0x90020000)
#define UART_FR (*(volatile uint32_t *)0x90020018)

void hn_serial_write(const char *s, size_t n) {
    for (size_t i = 0; i < n; i++) {
        for (int spin = 0; spin < 100000 && (UART_FR & (1 << 5)); spin++) {}
        UART_DR = (uint8_t)s[i];
    }
}

uint32_t hn_rtc_seconds(void) { return RTC_SECONDS; }

/* ---- randomness (HashMap seeds; not cryptographic) ------------------------ */

ssize_t getrandom(void *buf, size_t len, unsigned flags) {
    (void)flags;
    static uint32_t x;
    if (!x) x = (RTC_SECONDS * 2654435761u) ^ (uint32_t)clock() ^ 0x9E3779B9u;
    uint8_t *b = buf;
    for (size_t i = 0; i < len; i++) {
        x ^= x << 13; x ^= x >> 17; x ^= x << 5;
        b[i] = (uint8_t)x;
    }
    return (ssize_t)len;
}
