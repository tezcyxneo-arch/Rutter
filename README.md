# Rutter

<p align="center">
  <strong>A statically typed systems programming language with ownership checks, a bytecode VM, and native Rust compilation.</strong>
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#language-tour">Language tour</a> ·
  <a href="#compilation">Compilation</a> ·
  <a href="#package-management">Packages</a> ·
  <a href="#development">Development</a>
</p>

Rutter is a statically typed systems programming language with ownership checks, a bytecode VM, and native Rust compilation. It uses a Rust-style brace and semicolon syntax as well as the legacy indentation syntax, with explicit types, ownership & borrowing checks, executable contracts, and compilation to both bytecode and native Rust. The compiler supports a Rust-based native build path, a C11 backend for a scalar subset, and a JavaScript subset for browser projects. Verify contracts over bounded ranges with `rutter verify`.

## Quick start

Install Rust and Cargo to build the compiler from source.

```powershell
cargo build --release --locked
.\target\release\rutter.exe run examples/hello.rt
.\target\release\rutter.exe check examples/ownership.rt
```

On Linux and macOS, use `./target/release/rutter` in place of the Windows executable.

## Language tour

```rutter
fn square(n: Int) -> Int {
    requires(n >= 0 && n <= 1000);
    ensures(result >= 0);
    return n * n;
}

fn main() {
    println("{}", square(12));
}
```

The compiler checks types and ownership before execution. Contracts can be checked at runtime and explored over a bounded integer range with `verify`.

`Option` and `Result` are built in: `Option.Some(x)` / `Option.None` and
`Result.Ok(x)` / `Result.Err(e)` infer their concrete type from the surrounding
annotation, return type, assignment, call argument, or container element.
Ambiguous constructors such as a bare `Option.None` require an explicit type
annotation. See [Option and Result rules](docs/LANGUAGE.md#types).

```powershell
.\target\release\rutter.exe test examples/generics.rt
.\target\release\rutter.exe verify examples/contracts.rt square -2 20
```

Browse [language examples](examples/) for functions, collections, ownership, structs, enums, generics, tuples, HashMap, and foreign calls. See [language rules](docs/LANGUAGE.md) for ownership and borrowing semantics.

## Compilation

| Command | Output | Requirements |
| --- | --- | --- |
| `rutter run file.rt` | Runs bytecode in the VM | Compiler executable |
| `rutter build file.rt` | Standalone executable with embedded VM bytecode | Compiler executable only |
| `rutter emit-c file.rt output.c` | Standalone C11 source | Compiler executable |
| `rutter build-c file.rt output.exe` | Native executable through C11 | C compiler and linker |
| `rutter build-lib file.rt` | C ABI shared library (scalar exports) | C compiler and linker |

`rutter build` does not invoke `rustc` or maintain generated Rust code. It packages the current Rutter VM runtime with the compiled bytecode appended, so the output runs directly in the embedded runtime without parsing or compiling again at startup. On macOS, where appending data to a signed Mach-O binary breaks code signing, the output is a self-extracting shell launcher that extracts the unchanged runtime and bytecode into a cache directory and executes them. Use `rutter run` for the same bytecode without creating a file.

For the C backend, from a Windows Developer Command Prompt with MSVC available (the compiler also discovers Visual Studio Build Tools automatically via `vswhere`):

For example, from a Windows Developer Command Prompt with MSVC available:

```powershell
.\target\release\rutter.exe emit-c examples/hello.rt target/hello.c
.\target\release\rutter.exe build-c examples/hello.rt target/hello-c.exe
.\target\hello-c.exe
```

The C backend supports integer, Boolean and string values, functions, conditionals, loops, assertions and contracts within its supported subset. Unsupported constructs produce a compilation error. Set `CC` to select a C compiler such as `clang`, `gcc` or `cl`. See [C backend](docs/C_BACKEND.md) for details.

## Package management

[`rut`](https://github.com/tezcyxneo-arch/rut) 1.1 is the separately maintained Rutter package manager. It provides project creation, dependency installation, updates, removal, inspection, locking and compiler commands (including `build-lib` and `build-js`). Project `rut build` uses the compiler's rustc-free embedded-bytecode bundler.

After installing `rut` and `rutter` on your PATH:

```powershell
rut init my_app
Set-Location my_app
rut run
rut install package-name
rut list
rut update
rut remove package-name
```

`rut update` upgrades pinned registry dependencies to their latest available versions and refreshes the lockfile; local path dependencies are left unchanged. `rut list` shows direct dependencies and `rut info package-name` shows published versions.

The registry is local by default, under `.rutter/registry` in the user's home directory. Set `RUTTER_REGISTRY` to an HTTP(S) URL to install packages from a public/static registry (`<base>/<name>/versions.txt` and `<base>/<name>/<version>/...`). Use `RUTTER_HOME` to select the local cache location. Automatic conversion of arbitrary Python or Rust packages is not available yet. See [repository separation](docs/REPO_SEPARATION.md).

## Tux: interpreted models

[`libs/tux/`](libs/tux/) contains Tux, an interpreted AI-model runtime written in
Rutter. A model is expressed as code-like instructions and weights, and is
executed directly by the `tux_run` interpreter in the Rutter VM without a
compilation or native build step. See [Tux documentation](docs/TUX.md) for the
instruction set, tokenizer, demo model, and design rationale.

```powershell
.\target\release\rutter.exe run libs/tux/tux_model.rt
```

## Desktop projects

The Windows desktop host displays Rutter projects using WebView2. Build the host with:

```powershell
cargo build --manifest-path desktop-host/Cargo.toml --release --locked
```

See [Projects](Projects/README.md) for the Snake and HelloWorld applications and their launch instructions.

## Current capabilities and limits

- `rutter build` produces a standalone executable that embeds the VM and compiled bytecode; no `rustc` or other external compiler is invoked. `rutter build-c` and `rutter build-lib` use the optional C backend, which covers a smaller scalar subset and requires a C compiler.
- C ABI calls support selected scalar/string types (up to 3 parameters). Shared libraries need compatible C exports. The Python bridge requires Python and launches a process per call.
- `http_get` supports `http://` and `https://` text responses.
- `verify` supports formal symbolic proof (`rutter verify <file.rt> <fn>`) and bounded exhaustive checking (`rutter verify <file.rt> <fn> <min> <max>`). It does not prove compiler correctness.

Read [verification](docs/VERIFICATION.md) and [production goals](docs/PRODUCTION_GOALS.md) for the current scope.

## Development

```powershell
cargo fmt --check
cargo test --locked
if [ -f rut/Cargo.toml ]; then cargo test --manifest-path rut/Cargo.toml --locked; fi
```

The compiler and `rut` have separate Cargo manifests. When changing the shared package API, keep the compiler snapshot synchronized with `rut/src/lib.rs`. See [contributors](CONTRIBUTORS.md).

## License

[MIT](LICENSE)
