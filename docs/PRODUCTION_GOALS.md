# Production goals

## Current state

Executable builds bundle the Rutter VM runtime with compiled bytecode and do not invoke `rustc` or another external compiler. VM and built-executable tests cover selected language features. The optional C backend/build-lib path covers a scalar subset and supports selected C ABI exports and imports. Python calls require a Python runtime. Full formal equivalence of backends has not been proven.

A historical Windows benchmark of one million integer operations reported average times of 13.58 ms for native Rutter, 13.29 ms for Rust, and 1765.12 ms for the VM across three runs. All produced 666452314. These measurements include process startup and cover one workload. No C comparison was made.

## Goals

- Define ownership and lifetime semantics and test invalid programs.
- Measure runtime, peak memory, and compilation time against C++ and Rust using equivalent workloads and optimization settings.
- Develop an independent native backend and compare it with the VM.
- Expand standard libraries, package distribution, and editor tools.
- Document foreign resource ownership and error behavior.
- Establish platform and regression testing before a stable release.

Arbitrary Rust libraries lack a stable general ABI. Use C-compatible exports or dedicated integration. Python modules require a compatible interpreter and extension runtime. An online registry and automatic conversion of arbitrary packages remain future work.
