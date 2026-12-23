# Ports

Small Rutter ports of popular library ideas:

- `leftpad.rt` — port of the npm `left-pad` string padding helpers (`left_pad`, `right_pad`, `repeat`).
- `stats.rt` — port of simple-statistics-style integer helpers (`sum`, `mean_int`, `min_int`, `max_int`, `range_int`, `variance_scaled`).
- `listutil.rt` — port of lodash-style list helpers (`contains_int`, `index_of_int`, `reverse_int`, `take_int`, `drop_int`, `count_int`).
- `mathlib.rt` — port of common Python/C math helpers (`gcd`, `lcm`, `pow_int`, `factorial`, `is_prime`, `clamp`, `sign`).
- `algo.rt` — port of common algorithm utilities (`linear_search`, `binary_search`, `is_sorted`, `bubble_sort`, `unique_sorted`).
- `deque.rt` — port of common queue/stack helpers over lists (`queue_push`, `queue_pop_front`, `stack_push`, `stack_pop`).

Run:

```powershell
./target/release/rutter.exe run libs/leftpad.rt
./target/release/rutter.exe run libs/stats.rt
./target/release/rutter.exe run libs/listutil.rt
./target/release/rutter.exe run libs/mathlib.rt
./target/release/rutter.exe run libs/algo.rt
./target/release/rutter.exe run libs/deque.rt
```
