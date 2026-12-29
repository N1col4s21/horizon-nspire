/* The USB cable to the laptop (hzbridge), for multiplayer.
 *
 * Interrupts are off in an Ndless program, so the OS USB stack is dead: this
 * polls the controller itself on EP1, the OS's already-configured endpoint
 * (the FOTG210-style driver of nspire-remote / nspire-web, proven on a real
 * CX II). Packets are at most 512 bytes.
 *
 * Rules learnt there:
 *  - before the laptop's 7-byte hello, only 7-byte packets are taken (TI's
 *    own NNSE frames are >= 12 bytes and belong to the OS);
 *  - never clear a DMA-done bit this code did not cause.
 */
#include <libndls.h>
#include <stdint.h>
#include <string.h>

#define USBB 0xB0000000u
#define R(o) (*(volatile uint32_t *)(USBB + (o)))
#define REG_GISR1   0x148
#define REG_EPMAP   0x1A0
#define REG_FIFOCNT 0x1B0           /* + 4*fifo: bits 0-10 byte count, bit 12 reset */
#define REG_DMACTL  0x300           /* + 8*ch, ch = fifo+1 */
#define REG_DMAADR  0x304
#define REG_DMASR   0x328
#define HELLO_LEN 7

static int in_fifo, out_fifo, opened, pc_seen, tx_busy;
static uint8_t rxbuf[512] __attribute__((aligned(32)));
static uint8_t txbuf[512] __attribute__((aligned(32)));

static void dc_clean_inv(const void *p, int n)
{
    uintptr_t a = (uintptr_t)p & ~31u, e = (uintptr_t)p + n;
    for (; a < e; a += 32)
        __asm__ volatile("mcr p15, 0, %0, c7, c14, 1" ::"r"(a));
    __asm__ volatile("mcr p15, 0, %0, c7, c10, 4" ::"r"(0));
}
static void dc_inv(const void *p, int n)
{
    uintptr_t a = (uintptr_t)p & ~31u, e = (uintptr_t)p + n;
    for (; a < e; a += 32)
        __asm__ volatile("mcr p15, 0, %0, c7, c6, 1" ::"r"(a));
}
static int dma_wait(int ch)
{
    for (int i = 0; i < 2000000; i++)
        if (R(REG_DMASR) & (1u << ch)) {
            R(REG_DMASR) = 1u << ch;
            return 1;
        }
    return 0;
}
static int dma_start(int fifo, void *buf, int len, int to_pc)
{
    int ch = fifo + 1;
    R(REG_DMASR) = 1u << ch;
    R(REG_DMAADR + 8 * ch) = (uint32_t)buf;
    R(REG_DMACTL + 8 * ch) = ((uint32_t)len << 8) | (to_pc ? 2 : 0) | 1;
    return ch;
}

/* 1 on a CX II (the only model with this controller) */
int hn_link_open(void)
{
    if (!is_cx2)
        return 0;
    uint32_t map = R(REG_EPMAP);   /* EP1: low nibble IN fifo, high nibble OUT fifo */
    in_fifo = map & 3;
    out_fifo = (map >> 4) & 3;
    pc_seen = 0;
    tx_busy = 0;
    opened = 1;
    return 1;
}

/* the laptop said hello: from now on every packet is ours */
void hn_link_seen(int seen)
{
    pc_seen = seen;
}

/* one waiting packet into dst; its length, or 0 */
int hn_link_rx(uint8_t *dst, int room)
{
    if (!opened)
        return 0;
    uint32_t g = R(REG_GISR1);
    if (!(g & (3u << (out_fifo * 2))))
        return 0;
    int n = R(REG_FIFOCNT + 4 * out_fifo) & 0x7FF;
    if (n <= 0)
        return 0;
    if (!pc_seen && n != HELLO_LEN)
        return 0;                  /* not ours: the OS's */
    if (n > 512)
        n = 512;
    dc_clean_inv(rxbuf, n);
    if (!dma_wait(dma_start(out_fifo, rxbuf, n, 0)))
        return 0;
    if (n > room)
        n = room;
    /* The DMA's "done" comes before all of its writes have reached memory
     * (seen on the real calc: each packet's first bytes right, the rest
     * stale). A moment for them, then read until two reads a moment apart agree. */
    for (volatile int d = 0; d < 3000; d++) {}
    for (int tries = 0; tries < 64; tries++) {
        dc_inv(rxbuf, n);
        memcpy(dst, rxbuf, n);
        for (volatile int d = 0; d < 400; d++) {}
        dc_inv(rxbuf, n);
        if (memcmp(dst, rxbuf, n) == 0)
            break;
    }
    return n;
}

/* 1 when a packet can be sent (the last one left the FIFO) */
int hn_link_tx_ready(void)
{
    if (!opened)
        return 0;
    if (tx_busy && (R(REG_DMASR) & (1u << (in_fifo + 1)))) {
        R(REG_DMASR) = 1u << (in_fifo + 1);
        tx_busy = 0;
    }
    return !tx_busy && (R(REG_FIFOCNT + 4 * in_fifo) & 0x7FF) == 0;
}

void hn_link_tx(const uint8_t *buf, int n)
{
    if (!opened || n <= 0)
        return;
    if (n > 512)
        n = 512;
    memcpy(txbuf, buf, n);
    dc_clean_inv(txbuf, n);
    dma_start(in_fifo, txbuf, n, 1);
    tx_busy = 1;
}

/* a report nobody read: not left in the FIFO for the OS */
void hn_link_drop_out(void)
{
    if (opened)
        R(REG_FIFOCNT + 4 * in_fifo) = 1u << 12;
}

/* the 1 Hz real-time clock (the only clock to trust for timeouts) */
uint32_t hn_link_rtc(void)
{
    return *(volatile uint32_t *)0x90090000;
}
