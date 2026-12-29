// fbharness: Firebird's core driven by a script, for testing Ndless programs
// without a person at the emulator. Replaces firebird's headless/main.cpp.
//
//   fbharness --boot1 B --flash F [--snapshot S] --script FILE [--max-seconds N]
//
// Script, one command per line (# comments). Time is emulated time; each
// command finishes before the next starts.
//   wait MS                 let the calculator run
//   key NAME [MS]           press a key (see key_names) for MS, then 250 ms pause
//   type TEXT               letters/digits/space, one key each
//   keydown NAME | keyup NAME   hold a key / let it go (key combinations)
//   arrow up|down|left|right [MS]   touchpad arrow click
//   touch X Y | untouch | tpress | trelease   the finger on the touchpad
//                           (X, Y thousandths, Y from the bottom), pressed in
//   shot FILE.png           save the LCD
//   connect                 plug the USB cable in
//   mkdir REMOTE | put LOCAL REMOTE | get REMOTE LOCAL | del REMOTE | sendos OS.tcc2
//   save SNAPSHOT           write a Firebird snapshot (and keep running)
//   reset                   reset the calculator (the OS installer needs one)
//   boot [TRIES] [MS]       reset until the OS is up (it can hang on the boot bar)
//   saveflash               write the emulated flash back to the --flash file
//   profile FILE | off      from now on (or no more) write "ms pc lr" of the
//                           guest CPU to FILE every 10 ms of emulated time
//   echo TEXT | quit
// Every guest warning (data/prefetch aborts, bad ports...) is printed to
// stdout with the PC; the emulator never stops in its debugger.
#include <cerrno>
#include <cstdarg>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <sstream>
#include <string>
#include <vector>

#include <zlib.h>

#include "core/debug.h"
#include "core/emu.h"
#include "core/flash.h"
#include "core/keypad.h"
#include "core/lcd.h"
#include "core/mem.h"
#include "core/misc.h"
#include "core/usblink.h"
#include "core/usblink_queue.h"

extern bool usblink_connected;

// ---- what the core expects from a frontend --------------------------------

static unsigned warn_count;

void gui_debug_vprintf(const char *fmt, va_list ap) { vprintf(fmt, ap); fflush(stdout); }
void gui_debug_printf(const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    if (strncmp(fmt, "Warning", 7) == 0)
        warn_count++;
    gui_debug_vprintf(fmt, ap);
    va_end(ap);
}
void gui_status_printf(const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    gui_debug_vprintf(fmt, ap);
    va_end(ap);
    putchar('\n');
}
void gui_perror(const char *msg) { gui_debug_printf("%s: %s\n", msg, strerror(errno)); }
void gui_debugger_entered_or_left(bool) {}
void gui_debugger_request_input(debug_input_cb callback)
{
    // Never sit in the debugger: print where we are and continue.
    if (callback) {
        static int entries;
        printf("[harness] debugger entered at %08x, continuing\n", arm.reg[15]);
        if (entries++ < 3) {   // the registers, the first times
            printf("[harness] cpsr %08x\n", get_cpsr());
            for (int i = 0; i < 16; i++)
                printf("[harness] r%-2d %08x%s", i, arm.reg[i], i % 4 == 3 ? "\n" : "  ");
            // FB_CRASH_PEEK=ADDR:WORDS also shows memory there (a program's state)
            if (const char *e = getenv("FB_CRASH_PEEK")) {
                uint32_t a = strtoul(e, nullptr, 0);
                int n = strchr(e, ':') ? atoi(strchr(e, ':') + 1) : 16;
                for (int i = 0; i < n; i++, a += 4) {
                    uint32_t *p = (uint32_t *)phys_mem_ptr(a, 4);
                    printf("[harness] crashpeek %08x = %08x\n", a, p ? *p : 0xDEADDEAD);
                }
            }
        } else if (entries > 20) {
            printf("[harness] stuck in the debugger: stopping\n");
            exiting = true;
        }
        callback("c");
    }
}
static long now_ms;                // emulated time since start

// The guest's serial port, each line stamped with emulated time: a clock
// programs can use for benchmarks (the RTC follows the host's real clock).
void gui_putchar(char c)
{
    static bool line_start = true;
    if (line_start) printf("[serial %8.3fs] ", now_ms / 1000.0);
    putc(c, stdout);
    line_start = c == '\n';
    if (line_start) fflush(stdout);
}
int gui_getchar() { return -1; }
void gui_set_busy(bool) {}
void gui_show_speed(double) {}
void gui_usblink_changed(bool) {}
void throttle_timer_off() {}
void throttle_timer_on() {}
void throttle_timer_wait(unsigned int) {}
void do_stuff(int) {}

// ---- keys ------------------------------------------------------------------

// Firebird's keymap.h, row by row (11 columns).
static const char *const key_names[8 * 11] = {
    "ret", "enter", nullptr, "neg", "space", "z", "y", "0", "punct", "on", nullptr,
    "x", "w", "v", "3", "u", "t", "s", "1", "pi", "trig", "pow10",
    "r", "q", "p", "6", "o", "n", "m", "4", "ee", "squ", nullptr,
    "l", "k", "j", "9", "i", "h", "g", "7", "div", "exp", nullptr,
    "f", "e", "d", nullptr, "c", "b", "a", "equ", "mult", "pow", nullptr,
    nullptr, "var", "minus", "pright", "dot", "pleft", "5", "cat", "metrix", "del", "pad",
    "flag", nullptr, "plus", "doc", "2", "menu", "8", "esc", nullptr, "tab", nullptr,
    nullptr, nullptr, nullptr, nullptr, nullptr, nullptr, nullptr, nullptr, "shift", "ctrl", "comma",
};

static int key_index(const std::string &name)
{
    std::string n = name == "home" ? "on" : name;
    for (int i = 0; i < 8 * 11; i++)
        if (key_names[i] && n == key_names[i])
            return i;
    return -1;
}

static void touch_arrow(const std::string &dir, bool down)
{
    if (down) {
        if (dir == "up")         { keypad.touchpad_x = TOUCHPAD_X_MAX / 2; keypad.touchpad_y = TOUCHPAD_Y_MAX; }
        else if (dir == "down")  { keypad.touchpad_x = TOUCHPAD_X_MAX / 2; keypad.touchpad_y = 0; }
        else if (dir == "left")  { keypad.touchpad_x = 0; keypad.touchpad_y = TOUCHPAD_Y_MAX / 2; }
        else                     { keypad.touchpad_x = TOUCHPAD_X_MAX; keypad.touchpad_y = TOUCHPAD_Y_MAX / 2; }
    }
    keypad.touchpad_contact = keypad.touchpad_down = down;
    keypad.kpc.gpio_int_active |= 0x800;
    keypad_int_check();
}

// ---- screenshots -----------------------------------------------------------

static void png_chunk(FILE *f, const char *type, const unsigned char *data, uint32_t len)
{
    unsigned char be[4] = {(unsigned char)(len >> 24), (unsigned char)(len >> 16), (unsigned char)(len >> 8), (unsigned char)len};
    fwrite(be, 1, 4, f);
    fwrite(type, 1, 4, f);
    if (len) fwrite(data, 1, len, f);
    uLong crc = crc32(0, (const Bytef *)type, 4);
    if (len) crc = crc32(crc, data, len);
    unsigned char c[4] = {(unsigned char)(crc >> 24), (unsigned char)(crc >> 16), (unsigned char)(crc >> 8), (unsigned char)crc};
    fwrite(c, 1, 4, f);
}

static bool save_png(const std::string &path)
{
    static uint16_t fb[320 * 240];
    lcd_cx_draw_frame(fb);
    std::vector<unsigned char> raw((320 * 3 + 1) * 240);
    for (int y = 0; y < 240; y++) {
        unsigned char *row = &raw[y * (320 * 3 + 1)];
        row[0] = 0;
        for (int x = 0; x < 320; x++) {
            uint16_t p = fb[y * 320 + x];
            row[1 + x * 3] = (p >> 11 & 31) * 255 / 31;
            row[2 + x * 3] = (p >> 5 & 63) * 255 / 63;
            row[3 + x * 3] = (p & 31) * 255 / 31;
        }
    }
    uLongf zlen = compressBound(raw.size());
    std::vector<unsigned char> z(zlen);
    if (compress2(z.data(), &zlen, raw.data(), raw.size(), 6) != Z_OK)
        return false;
    FILE *f = fopen(path.c_str(), "wb");
    if (!f) return false;
    static const unsigned char sig[8] = {0x89, 'P', 'N', 'G', 13, 10, 26, 10};
    fwrite(sig, 1, 8, f);
    unsigned char ihdr[13] = {0, 0, 1, 64, 0, 0, 0, 240, 8, 2, 0, 0, 0};
    png_chunk(f, "IHDR", ihdr, 13);
    png_chunk(f, "IDAT", z.data(), zlen);
    png_chunk(f, "IEND", nullptr, 0);
    fclose(f);
    return true;
}

// ---- the script ------------------------------------------------------------

static std::vector<std::vector<std::string>> script;
static size_t pc_line;
static long busy_ms;               // the current command keeps running this long
static long max_ms = 600000;
static int pending_key = -1;       // released when busy_ms runs out
static std::string pending_arrow;
static bool waiting_usb;           // a usblink operation is in flight
static long usb_deadline;          // a get of a missing file never calls back
static int usb_result;
static bool waiting_connect;
static long connect_deadline;
static std::string pending_save;
static FILE *prof;                 // the profile being written, if any

// "boot TRIES MS": the CX II OS sometimes hangs on the boot bar in Firebird and
// a reset fixes it, so reset until the screen turns light (the boot screens
// are black, the OS's are mostly white).
static int boot_tries_left;
static long boot_wait_ms;
static long boot_check_at;

static unsigned lcd_brightness()
{
    static uint16_t fb[320 * 240];
    lcd_cx_draw_frame(fb);
    unsigned long sum = 0;
    for (int i = 0; i < 320 * 240; i++)
        sum += (fb[i] >> 11 & 31) + (fb[i] >> 6 & 31) + (fb[i] & 31);
    return sum * 100 / (320UL * 240 * 93);
}

static void usb_progress(int progress, void *)
{
    if (progress < 0 || progress == 100) {
        usb_result = progress;
        waiting_usb = false;
    }
}

static void next_command()
{
    while (pc_line < script.size()) {
        const auto &c = script[pc_line++];
        const std::string &op = c[0];
        auto arg = [&](size_t i) { return i < c.size() ? c[i] : std::string(); };
        printf("[%7.2fs] %s", now_ms / 1000.0, op.c_str());
        for (size_t i = 1; i < c.size(); i++) printf(" %s", c[i].c_str());
        printf("\n");
        fflush(stdout);

        if (op == "wait") { busy_ms = atol(arg(1).c_str()); return; }
        if (op == "echo") continue;
        if (op == "profile") {
            if (prof) { fclose(prof); prof = nullptr; }
            if (arg(1) != "off" && !(prof = fopen(arg(1).c_str(), "w"))) printf("[harness] can't write %s\n", arg(1).c_str());
            continue;
        }
        if (op == "quit") { exiting = true; return; }
        if (op == "key") {
            int k = key_index(arg(1));
            if (k < 0) { printf("[harness] unknown key %s\n", arg(1).c_str()); continue; }
            keypad_set_key(k / 11, k % 11, true);
            pending_key = k;
            busy_ms = c.size() > 2 ? atol(arg(2).c_str()) : 120;
            return;
        }
        // keydown NAME / keyup NAME: hold keys together (a key combination), let go later
        if (op == "keydown" || op == "keyup") {
            int k = key_index(arg(1));
            if (k < 0) { printf("[harness] unknown key %s\n", arg(1).c_str()); continue; }
            keypad_set_key(k / 11, k % 11, op == "keydown");
            continue;
        }
        if (op == "type") {
            // expand into key commands right after this line
            std::string text;
            for (size_t i = 1; i < c.size(); i++) { if (i > 1) text += ' '; text += c[i]; }
            std::vector<std::vector<std::string>> keys;
            for (char ch : text)
                keys.push_back({"key", ch == ' ' ? std::string("space") : std::string(1, (char)tolower(ch))});
            script.insert(script.begin() + pc_line, keys.begin(), keys.end());
            continue;
        }
        // the finger: touch X Y (thousandths of the pad, y from the bottom),
        // untouch, and the pad pressed in / let go where the finger is
        if (op == "touch" || op == "untouch" || op == "tpress" || op == "trelease") {
            if (op == "touch") {
                keypad.touchpad_x = (int)(atol(arg(1).c_str()) * (long)TOUCHPAD_X_MAX / 1000);
                keypad.touchpad_y = (int)(atol(arg(2).c_str()) * (long)TOUCHPAD_Y_MAX / 1000);
                keypad.touchpad_contact = 1;
            } else if (op == "untouch") {
                keypad.touchpad_contact = keypad.touchpad_down = 0;
            } else {
                keypad.touchpad_down = op == "tpress";
                if (keypad.touchpad_down) keypad.touchpad_contact = 1;
            }
            keypad.kpc.gpio_int_active |= 0x800;
            keypad_int_check();
            continue;
        }
        if (op == "arrow") {
            pending_arrow = arg(1);
            touch_arrow(pending_arrow, true);
            busy_ms = c.size() > 2 ? atol(arg(2).c_str()) : 120;
            return;
        }
        if (op == "shot") {
            printf("[harness] %s %s\n", save_png(arg(1)) ? "saved" : "FAILED to save", arg(1).c_str());
            continue;
        }
        if (op == "connect") {
            usblink_connect();
            waiting_connect = true;
            connect_deadline = now_ms + 30000;
            return;
        }
        if (op == "put" || op == "get" || op == "mkdir" || op == "del" || op == "sendos") {
            waiting_usb = true;
            usb_deadline = now_ms + (op == "sendos" ? 600000 : op == "put" ? 120000 : 20000);
            usb_result = 0;
            if (op == "put") usblink_queue_put_file(arg(1), arg(2), usb_progress, nullptr);
            else if (op == "sendos") usblink_queue_send_os(arg(1), usb_progress, nullptr);
            else if (op == "get") usblink_queue_download(arg(1), arg(2), usb_progress, nullptr);
            else if (op == "mkdir") usblink_queue_new_dir(arg(1), usb_progress, nullptr);
            else usblink_queue_delete(arg(1), false, usb_progress, nullptr);
            return;
        }
        if (op == "save") { pending_save = arg(1); exiting = true; return; }
        if (op == "reset") { cpu_events |= EVENT_RESET; continue; }
        if (op == "boot") {
            boot_tries_left = c.size() > 1 ? atoi(arg(1).c_str()) : 6;
            boot_wait_ms = c.size() > 2 ? atol(arg(2).c_str()) : 45000;
            boot_check_at = now_ms + boot_wait_ms;
            return;
        }
        // dumpmem ADDR LEN FILE: physical guest memory to a file (hex or decimal)
        if (op == "dumpmem") {
            uint32_t addr = strtoul(arg(1).c_str(), nullptr, 0);
            uint32_t len = strtoul(arg(2).c_str(), nullptr, 0);
            FILE *f = fopen(arg(3).c_str(), "wb");
            uint32_t done = 0;
            if (f) {
                std::vector<uint8_t> zero(4096, 0);
                for (uint32_t off = 0; off < len; off += 4096) {
                    uint32_t n = len - off < 4096 ? len - off : 4096;
                    void *p = phys_mem_ptr(addr + off, n);
                    fwrite(p ? p : zero.data(), 1, n, f);
                    if (p) done += n;
                }
                fclose(f);
            }
            printf("[harness] dumpmem %08x+%x -> %s: %s (%u bytes mapped)\n", addr, len, arg(3).c_str(), f ? "ok" : "FAILED", done);
            continue;
        }
        // peek ADDR [COUNT]: physical words, RAM or MMIO (e.g. LCD controller registers)
        if (op == "peek") {
            uint32_t addr = strtoul(arg(1).c_str(), nullptr, 0);
            int n = c.size() > 2 ? atoi(arg(2).c_str()) : 1;
            for (int i = 0; i < n; i++, addr += 4) {
                uint32_t *p = (uint32_t *)phys_mem_ptr(addr, 4);
                printf("[harness] peek %08x = %08x\n", addr, p ? *p : mmio_read_word(addr));
            }
            continue;
        }
        if (op == "saveflash") {
            printf("[harness] flash %s\n", flash_save_changes() ? "written" : "write FAILED");
            continue;
        }
        printf("[harness] unknown command %s\n", op.c_str());
    }
    printf("[harness] script done\n");
    exiting = true;
}

// Called by the core every 10 ms of emulated time.
void gui_do_stuff(bool)
{
    now_ms += 10;
    if (prof) fprintf(prof, "%ld %08x %08x\n", now_ms, arm.reg[15], arm.reg[14]);
    if (now_ms > max_ms) {
        printf("[harness] time limit reached\n");
        exiting = true;
        return;
    }
    if (waiting_connect) {
        if (usblink_connected) { waiting_connect = false; printf("[harness] usb connected\n"); }
        else if (now_ms > connect_deadline) { waiting_connect = false; printf("[harness] usb connect TIMED OUT\n"); }
        else return;
    }
    if (waiting_usb) {
        if (now_ms < usb_deadline) return;
        printf("[harness] usb operation TIMED OUT (missing file?)\n");
        usblink_queue_reset();
        waiting_usb = false;
    }
    if (boot_tries_left > 0) {
        if (now_ms < boot_check_at) return;
        unsigned b = lcd_brightness();
        if (b >= 50) {
            printf("[harness] booted (screen brightness %u%%)\n", b);
            boot_tries_left = 0;
        } else if (--boot_tries_left > 0) {
            printf("[harness] still on the boot screen (brightness %u%%), resetting\n", b);
            cpu_events |= EVENT_RESET;
            boot_check_at = now_ms + boot_wait_ms;
            return;
        } else {
            printf("[harness] boot FAILED (brightness %u%%)\n", b);
        }
    }
    if (usb_result) { printf("[harness] usb result %d\n", usb_result); usb_result = 0; }
    if (busy_ms > 0) {
        busy_ms -= 10;
        if (busy_ms > 0) return;
        if (pending_key >= 0) {
            keypad_set_key(pending_key / 11, pending_key % 11, false);
            pending_key = -1;
            busy_ms = 250;
            return;
        }
        if (!pending_arrow.empty()) {
            touch_arrow(pending_arrow, false);
            pending_arrow.clear();
            busy_ms = 250;
            return;
        }
    }
    next_command();
}

static bool load_script(const char *path)
{
    std::ifstream in(path);
    if (!in) return false;
    std::string line;
    while (std::getline(in, line)) {
        if (!line.empty() && line.back() == '\r') line.pop_back();
        std::istringstream ss(line);
        std::vector<std::string> words;
        std::string w;
        while (ss >> w) words.push_back(w);
        if (words.empty() || words[0][0] == '#') continue;
        script.push_back(words);
    }
    return true;
}

int main(int argc, char *argv[])
{
    const char *boot1 = nullptr, *flash = nullptr, *snapshot = nullptr, *script_path = nullptr;
    for (int i = 1; i < argc; i++) {
        std::string a = argv[i];
        if (i + 1 >= argc) { fprintf(stderr, "missing value for %s\n", a.c_str()); return 1; }
        if (a == "--boot1") boot1 = argv[++i];
        else if (a == "--flash") flash = argv[++i];
        else if (a == "--snapshot") snapshot = argv[++i];
        else if (a == "--script") script_path = argv[++i];
        else if (a == "--max-seconds") max_ms = atol(argv[++i]) * 1000;
        else { fprintf(stderr, "unknown argument %s\n", a.c_str()); return 1; }
    }
    if (!script_path || (!snapshot && (!boot1 || !flash))) {
        fprintf(stderr, "usage: fbharness --boot1 B --flash F [--snapshot S] --script FILE [--max-seconds N]\n");
        return 2;
    }
    if (!load_script(script_path)) { perror(script_path); return 2; }

    if (boot1) path_boot1 = boot1;
    if (flash) path_flash = flash;
    print_on_warn = true;
    debug_on_warn = false;

    if (!emu_start(0, 0, snapshot)) { fprintf(stderr, "emu_start failed\n"); return 3; }
    turbo_mode = true;

    bool first = true;
    for (;;) {
        emu_loop(first && !snapshot);
        first = false;
        if (pending_save.empty()) break;
        bool ok = emu_suspend(pending_save.c_str());
        printf("[harness] snapshot %s %s\n", pending_save.c_str(), ok ? "saved" : "FAILED");
        pending_save.clear();
        if (pc_line >= script.size()) break;
    }
    if (prof) fclose(prof);
    printf("[harness] %.2f s emulated, %u warnings\n", now_ms / 1000.0, warn_count);
    return 0;
}
