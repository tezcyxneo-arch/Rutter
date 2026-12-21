# Rutter

Rutter is a general-purpose, statically typed programming language with indentation-based syntax, ownership and borrowing checks, a bytecode VM, and native builds through generated Rust.

## Quick start

Install Rust and Cargo, then build the compiler from this repository.

```powershell
cargo build --release --locked
.\target\release\rutter.exe run examples/hello.rt
.\target\release\rutter.exe check examples/ownership.rt
```

On Unix, use `./target/release/rutter`. Native builds currently require `rustc` on PATH.

```powershell
.\target\release\rutter.exe build examples/hello.rt
.\target\release\rutter.exe test examples/generics.rt
.\target\release\rutter.exe verify examples/contracts.rt square -2 20
```

## Language example

```rutter
fn square(n: Int) -> Int:
    requires(n >= 0 and n <= 1000)
    ensures(result >= 0)
    return n * n

fn main():
    print(square(12))
```

Examples cover lists, ownership, structs, enums, generics, contracts and external functions. See [examples](examples/) and [Projects](Projects/).

## Package manager

`rut` is maintained as a separate Rust project. Build it from its own repository or from the `rut/` directory in the development workspace.

```powershell
cargo build --manifest-path rut/Cargo.toml --release --locked
$env:RUTTER_COMPILER = (Resolve-Path .\target\release\rutter.exe).Path
.\rut\target\release\rut.exe init my-app
.\rut\target\release\rut.exe run my-app
```

With both executables on PATH, use `rut run`, `rut install <name>`, or `rut build --release` in a project directory. The current registry is local, under `.rutter/registry` in the user's home directory. Set `RUTTER_HOME` to change its location. See [repository separation](docs/REPO_SEPARATION.md).

## Desktop projects

On Windows, install the WebView2 Runtime and build the desktop host with `cargo build --manifest-path desktop-host/Cargo.toml --release --locked`. The Snake and HelloWorld projects compile their Rutter rules to JavaScript for display in the host. See [Projects](Projects/README.md) for usage.

## Current limits

Native compilation uses Rust source generation and `rustc`. The Python bridge requires Python and starts a process per call. C ABI support covers selected scalar and string types. Rust libraries need C-compatible exports. The HTTP runtime currently supports plain HTTP text responses. A shared online package registry and automatic conversion of arbitrary Python or Rust packages are not implemented.

Contract verification exhaustively checks a bounded integer range in the VM. It does not establish a mathematical proof of the compiler. See [verification](docs/VERIFICATION.md) and [production goals](docs/PRODUCTION_GOALS.md).

## Development

```powershell
cargo fmt --check
cargo test --locked
cargo test --manifest-path rut/Cargo.toml --locked
```

The compiler and `rut` each have their own Cargo manifest. Keep the compiler's API snapshot synchronized when changing `rut/src/lib.rs`. See [AGENTS.md](AGENTS.md) and [CONTRIBUTORS.md](CONTRIBUTORS.md).

## License

MIT. See [LICENSE](LICENSE).
