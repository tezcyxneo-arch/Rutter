#ifndef RUTTER_RUNTIME_H
#define RUTTER_RUNTIME_H

#include <stdbool.h>
#include <stdint.h>

int64_t rtr_add(int64_t a, int64_t b);
int64_t rtr_sub(int64_t a, int64_t b);
int64_t rtr_mul(int64_t a, int64_t b);
int64_t rtr_div(int64_t a, int64_t b);
int64_t rtr_mod(int64_t a, int64_t b);
int64_t rtr_shl(int64_t a, int64_t b);
int64_t rtr_shr(int64_t a, int64_t b);
int64_t rtr_abs(int64_t value);
int64_t rtr_length(const char *text);
void rtr_print_int(int64_t value);
void rtr_print_bool(bool value);
void rtr_print_str(const char *value);
void rtr_fail(const char *message);

#endif
