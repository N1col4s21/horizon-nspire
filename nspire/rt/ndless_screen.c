/* ndless_screen.c: the LCD and keypad for Rust programs. */
#include <os.h>
#include <stdint.h>

int hn_lcd_init(void) {
    return lcd_init(SCR_320x240_565) ? 1 : 0;
}

void hn_lcd_blit(const uint16_t *buf) {
    lcd_blit((void *)buf, SCR_320x240_565);
}

/* libndls' isKeyPressed, but with the hardware asked once (each call asked
 * the OS whether it is a touchpad and a classic model) and the touchpad
 * read once a frame (each arrow key read it over I2C): the same answers. */
static int tp = -1, classic;
static tpad_arrow_t arrow_now = TPAD_ARROW_NONE;
static void hardware(void) {
    if (tp < 0) {
        tp = is_touchpad ? 1 : 0;
        classic = is_classic ? 1 : 0;
    }
}
static int pressed(const t_key *key) {
    if (tp && key->tpad_arrow != TPAD_ARROW_NONE)
        return arrow_now == key->tpad_arrow;
    return !classic ^ ((tp ? !((*(volatile short *)(0x900E0000 + key->tpad_row)) & key->tpad_col)
                           : !((*(volatile short *)(0x900E0000 + key->row)) & key->col)));
}
#undef isKeyPressed
#define isKeyPressed(x) pressed(&(x))

/* hn_keys' touchpad scan, kept for hn_touchpad */
static touchpad_report_t last_report;
static int have_report;

/* The touchpad as hn_keys last read it: out[0] finger on it, out[1] pressed
 * in, out[2] x, out[3] y (0 at the bottom), out[4] width, out[5] height.
 * Returns 0 on a calculator without one. */
int hn_touchpad(int *out) {
    static int w, h;
    hardware();
    if (!tp || !have_report) return 0;
    if (!w) {
        touchpad_info_t *info = touchpad_getinfo();
        w = info && info->width ? info->width : 2328;
        h = info && info->height ? info->height : 1691;
    }
    out[0] = last_report.contact ? 1 : 0;
    out[1] = last_report.pressed ? 1 : 0;
    out[2] = last_report.x;
    out[3] = last_report.y;
    out[4] = w;
    out[5] = h;
    return 1;
}

/* Bits as in hzgame's game::keys. */
uint32_t hn_keys(void) {
    uint32_t k = 0;
    hardware();
    /* the touchpad, once: touchpad_arrow_pressed's answer for every arrow */
    arrow_now = TPAD_ARROW_NONE;
    if (tp) {
        touchpad_report_t report;
        if (touchpad_scan(&report) == 0) {
            last_report = report;
            have_report = 1;
        } else {
            have_report = 0;
        }
        if (report.pressed) arrow_now = report.arrow;
    }
    /* the arrows are touchpad clicks on the CX II: W/A/S/D, space and shift too */
    if (isKeyPressed(KEY_NSPIRE_UP) || isKeyPressed(KEY_NSPIRE_W)) k |= 1 << 0;     /* forward */
    if (isKeyPressed(KEY_NSPIRE_DOWN) || isKeyPressed(KEY_NSPIRE_S)) k |= 1 << 1;   /* back */
    if (isKeyPressed(KEY_NSPIRE_LEFT) || isKeyPressed(KEY_NSPIRE_A)) k |= 1 << 2;   /* strafe left */
    if (isKeyPressed(KEY_NSPIRE_RIGHT) || isKeyPressed(KEY_NSPIRE_D)) k |= 1 << 3;  /* strafe right */
    if (isKeyPressed(KEY_NSPIRE_SPACE)) k |= 1 << 8;                                /* jump */
    if (isKeyPressed(KEY_NSPIRE_SHIFT)) k |= 1 << 9;                                /* sneak */
    if (isKeyPressed(KEY_NSPIRE_8)) k |= 1 << 4;       /* look up */
    if (isKeyPressed(KEY_NSPIRE_2)) k |= 1 << 5;       /* look down */
    if (isKeyPressed(KEY_NSPIRE_4)) k |= 1 << 6;       /* turn left */
    if (isKeyPressed(KEY_NSPIRE_6)) k |= 1 << 7;       /* turn right */
    if (isKeyPressed(KEY_NSPIRE_PLUS)) k |= 1 << 8;    /* rise */
    if (isKeyPressed(KEY_NSPIRE_MINUS)) k |= 1 << 9;   /* sink */
    if (isKeyPressed(KEY_NSPIRE_ESC)) k |= 1 << 10;    /* pause / back */
    if (isKeyPressed(KEY_NSPIRE_ENTER) || isKeyPressed(KEY_NSPIRE_RET) || isKeyPressed(KEY_NSPIRE_CLICK))
        k |= 1 << 11;                                    /* select */
    if (isKeyPressed(KEY_NSPIRE_TAB)) k |= 1 << 12;      /* next field */
    if (isKeyPressed(KEY_NSPIRE_7)) k |= 1 << 13;        /* break */
    if (isKeyPressed(KEY_NSPIRE_9)) k |= 1 << 14;        /* place */
    if (isKeyPressed(KEY_NSPIRE_1)) k |= 1 << 15;        /* hotbar left */
    if (isKeyPressed(KEY_NSPIRE_3)) k |= 1 << 16;        /* hotbar right */
    if (isKeyPressed(KEY_NSPIRE_CTRL)) k |= 1 << 17;     /* sprint */
    return k;
}

/* The keys held now that type text, as characters (a-z, 0-9, space; '\b'
 * for del), capitals with shift; up to `max`, returns how many. */
int hn_text_keys(char *out, int max) {
    static const t_key *letters[26];
    static int ready;
    if (!ready) {
        const t_key *l[26] = {
            &KEY_NSPIRE_A, &KEY_NSPIRE_B, &KEY_NSPIRE_C, &KEY_NSPIRE_D, &KEY_NSPIRE_E, &KEY_NSPIRE_F,
            &KEY_NSPIRE_G, &KEY_NSPIRE_H, &KEY_NSPIRE_I, &KEY_NSPIRE_J, &KEY_NSPIRE_K, &KEY_NSPIRE_L,
            &KEY_NSPIRE_M, &KEY_NSPIRE_N, &KEY_NSPIRE_O, &KEY_NSPIRE_P, &KEY_NSPIRE_Q, &KEY_NSPIRE_R,
            &KEY_NSPIRE_S, &KEY_NSPIRE_T, &KEY_NSPIRE_U, &KEY_NSPIRE_V, &KEY_NSPIRE_W, &KEY_NSPIRE_X,
            &KEY_NSPIRE_Y, &KEY_NSPIRE_Z};
        for (int i = 0; i < 26; i++) letters[i] = l[i];
        ready = 1;
    }
    static const t_key *digits[10] = {&KEY_NSPIRE_0, &KEY_NSPIRE_1, &KEY_NSPIRE_2, &KEY_NSPIRE_3, &KEY_NSPIRE_4,
                                      &KEY_NSPIRE_5, &KEY_NSPIRE_6, &KEY_NSPIRE_7, &KEY_NSPIRE_8, &KEY_NSPIRE_9};
    int n = 0;
    hardware();
    int shift = isKeyPressed(KEY_NSPIRE_SHIFT);
    for (int i = 0; i < 26 && n < max; i++)
        if (isKeyPressed(*letters[i])) out[n++] = (char)((shift ? 'A' : 'a') + i);
    for (int i = 0; i < 10 && n < max; i++)
        if (isKeyPressed(*digits[i])) out[n++] = (char)('0' + i);
    if (n < max && isKeyPressed(KEY_NSPIRE_SPACE)) out[n++] = ' ';
    if (n < max && isKeyPressed(KEY_NSPIRE_DEL)) out[n++] = '\b';
    if (n < max && isKeyPressed(KEY_NSPIRE_NEGATIVE)) out[n++] = shift ? '_' : '-';
    /* the symbols commands need (/give @s ~ ~1 ~ minecraft:stone[axis=x]...) */
    static const struct { const t_key *key; char plain, shifted; } sym[] = {
        {&KEY_NSPIRE_DIVIDE, '/', '/'},   {&KEY_NSPIRE_PERIOD, '.', '.'}, {&KEY_NSPIRE_COMMA, ',', ','},
        {&KEY_NSPIRE_COLON, ':', ':'},    {&KEY_NSPIRE_EQU, '=', '='},    {&KEY_NSPIRE_QUOTE, '"', '"'},
        {&KEY_NSPIRE_LP, '(', '['},       {&KEY_NSPIRE_RP, ')', ']'},     {&KEY_NSPIRE_EXP, '^', '^'},
        {&KEY_NSPIRE_EE, '~', '~'},       {&KEY_NSPIRE_QUESEXCL, '@', '!'}, {&KEY_NSPIRE_MULTIPLY, '*', '*'},
        {&KEY_NSPIRE_PLUS, '+', '+'},     {&KEY_NSPIRE_MINUS, '-', '-'},  {&KEY_NSPIRE_LTHAN, '<', '{'},
        {&KEY_NSPIRE_GTHAN, '>', '}'},
    };
    for (unsigned i = 0; i < sizeof sym / sizeof sym[0] && n < max; i++)
        if (isKeyPressed(*sym[i].key)) out[n++] = shift ? sym[i].shifted : sym[i].plain;
    return n;
}
