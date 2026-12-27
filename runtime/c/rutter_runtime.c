#include "rutter_runtime.h"
#include <inttypes.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>

void rtr_fail(const char *message) {
    fprintf(stderr, "Runtime error: %s\n", message);
    exit(EXIT_FAILURE);
}

int64_t rtr_add(int64_t a, int64_t b) {
    if ((b > 0 && a > INT64_MAX - b) || (b < 0 && a < INT64_MIN - b))
        rtr_fail("Integer overflow");
    return a + b;
}

int64_t rtr_sub(int64_t a, int64_t b) {
    if ((b < 0 && a > INT64_MAX + b) || (b > 0 && a < INT64_MIN + b))
        rtr_fail("Integer overflow");
    return a - b;
}

int64_t rtr_mul(int64_t a, int64_t b) {
    if ((a > 0 && ((b > 0 && a > INT64_MAX / b) || (b < 0 && b < INT64_MIN / a))) ||
        (a < 0 && ((b > 0 && a < INT64_MIN / b) || (b < 0 && a < INT64_MAX / b))))
        rtr_fail("Integer overflow");
    return a * b;
}

int64_t rtr_div(int64_t a, int64_t b) {
    if (b == 0) rtr_fail("Division by zero");
    if (a == INT64_MIN && b == -1) rtr_fail("Integer overflow");
    return a / b;
}

int64_t rtr_mod(int64_t a, int64_t b) {
    if (b == 0) rtr_fail("Division by zero");
    if (a == INT64_MIN && b == -1) rtr_fail("Integer overflow");
    return a % b;
}

int64_t rtr_shl(int64_t a, int64_t b) {
    if (b < 0 || b >= 64) rtr_fail("Shift amount out of range (expected 0..63)");
    return (int64_t)((uint64_t)a << (unsigned)b);
}

int64_t rtr_shr(int64_t a, int64_t b) {
    if (b < 0 || b >= 64) rtr_fail("Shift amount out of range (expected 0..63)");
    if (a < 0) return (int64_t)~((~(uint64_t)a) >> (unsigned)b);
    return (int64_t)((uint64_t)a >> (unsigned)b);
}

int64_t rtr_abs(int64_t value) {
    return value < 0 ? rtr_sub(0, value) : value;
}

int64_t rtr_length(const char *text) {
    int64_t count = 0;
    const unsigned char *p = (const unsigned char *)text;
    while (*p) {
        if ((*p & 0xc0) != 0x80) ++count;
        ++p;
    }
    return count;
}

void rtr_print_int(int64_t value) { printf("%" PRId64, value); }
void rtr_print_bool(bool value) { fputs(value ? "true" : "false", stdout); }
void rtr_print_str(const char *value) { fputs(value, stdout); }
