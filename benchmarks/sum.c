#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>

static int64_t calculate(int64_t n) {
    int64_t x = 1;
    for (int64_t i = 0; i < n; ++i) {
        x = (x * 1664525 + 1013904223) % 1000000007;
    }
    return x;
}

int main(void) {
    printf("%" PRId64 "\n", calculate(1000000));
    return 0;
}
