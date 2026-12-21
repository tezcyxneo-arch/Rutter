# C11 backend

Rutter can generate standalone C11 source for a scalar subset of the language. The generated file includes the C runtime, so compiling it does not require Rust or the Rutter compiler on the destination machine.

## Generate and compile

```powershell
rutter emit-c examples/hello.rt hello.c
rutter build-c examples/hello.rt hello.exe
.\hello.exe
```

On Linux or macOS, use `rutter build-c examples/hello.rt hello` and `./hello`. The output path must not already exist. Omitting it selects a path derived from the source file.

`build-c` looks for `cc`, `clang`, `gcc` or `cl` on PATH. Set `CC` to a compiler executable to override discovery. On Windows, use a Visual Studio Developer Command Prompt for MSVC so its headers and linker are available. You can also compile the emitted source yourself, for example with `cc -std=c11 -O2 hello.c -o hello`.

## Supported scope

- `Int` (signed 64-bit), `Bool`, `Str` and functions returning `Unit`
- Scalar variables, integer arithmetic, comparisons and Boolean expressions
- Functions, conditionals, while loops, integer ranges, break and continue
- Printing in `main`, assertions and lowered contracts
- String length in Unicode scalar values for UTF-8 strings

Integer arithmetic checks overflow and division by zero. Strings are immutable, NUL-terminated UTF-8 literals or values passed between functions. Embedded NUL bytes are rejected.

## Limitations

Lists, floating-point values, structs, enums, generic functions, references, foreign calls and other unsupported operations are rejected by this backend. Use `rutter run` for VM execution or the existing `rutter build` Rust backend for supported programs outside this subset.

C compiler optimization and platform behavior depend on the selected toolchain. The backend is covered by integration tests that compile generated C and compare output with the VM when a C compiler is available.
