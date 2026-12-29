/* Entry point for Rust programs on Ndless: remember the program's path, then
 * run rust_entry() on a big heap-allocated stack (the OS stack is small and
 * Rust code, world generation especially, recurses deeply).
 * Clock calibration (hn_time_calibrate, ~2-3 s) is left to programs that
 * need precise timing: a program should show something on screen at once. */
#include <os.h>
#include <stdlib.h>

#ifndef HN_STACK_BYTES
#define HN_STACK_BYTES (2 * 1024 * 1024)
#endif

int rust_entry(void);
int hn_call_on_stack(void *top, int (*fn)(void));
void hn_timer_stop(void); /* ndless_rt.c: the OS timer settings back */
void hn_ramboost_start(void); /* ramboost.c: the OS's other pools for malloc */
void hn_ramboost_stop(void);

__asm__(
    ".text\n"
    ".arm\n"
    ".global hn_call_on_stack\n"
    "hn_call_on_stack:\n"
    "    push {r4, lr}\n"
    "    mov r4, sp\n"
    "    mov sp, r0\n"
    "    blx r1\n"
    "    mov sp, r4\n"
    "    pop {r4, pc}\n");

static const char *program_path = "";

/* The .tns being run (Ndless passes it as argv[0]), so a program can find
 * files next to itself. */
const char *hn_program_path(void) {
    return program_path;
}

void hn_msgbox(const char *title, const char *msg) {
    show_msgbox(title, msg);
}

void hn_fatal(const char *msg) {
    hn_timer_stop();
    show_msgbox("Rust", msg);
}

int main(int argc, char **argv) {
    if (argc > 0 && argv[0])
        program_path = argv[0];
    /* RAM Boost: on for as long as the program runs */
    hn_ramboost_start();
    char *stack = malloc(HN_STACK_BYTES);
    if (!stack) {
        show_msgbox("Rust", "Not enough memory for the program stack.");
        hn_ramboost_stop();
        return 1;
    }
    void *top = (void *)(((unsigned)(stack + HN_STACK_BYTES)) & ~7u);
    int r = hn_call_on_stack(top, rust_entry);
    free(stack);
    hn_timer_stop();
    hn_ramboost_stop();
    return r;
}
