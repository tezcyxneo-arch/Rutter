# Design notes

Rutter aims for readable syntax, predictable execution, and ownership checks. The implementation uses a bytecode VM and generates Rust for native builds.

## Ownership

Int, Float, Bool, and Str are copyable. Lists and structs containing owned fields move on assignment, by-value calls, and returns. Printing, length checks, indexing, and comparisons can inspect values without moving them.

Shared borrows use `&` and mutable borrows use `&mut`. References are limited to function parameters and call arguments. A mutable borrow must be exclusive. A moved mutable variable can be assigned a new value. Branches conservatively merge move states.

## Design goals

Longer-lived references, slices, broader generic data structures, independent native code generation, and structured concurrency remain goals. Each change needs specified semantics and tests across the VM and native backend.
