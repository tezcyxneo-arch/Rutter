#include <cstdint>
#include <iostream>

std::int64_t calculate(std::int64_t n) {
    std::int64_t x = 1;
    for (std::int64_t i = 0; i < n; ++i) {
        x = (x * 1664525 + 1013904223) % 1000000007;
    }
    return x;
}

int main() {
    std::cout << calculate(1000000) << '\n';
}
