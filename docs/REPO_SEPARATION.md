# Repository separation

Rutter contains the compiler, VM, standard library, editor tools, and examples. `rut` is a separate package manager with its own Cargo manifest, lockfile, source, and tests. Its current stable release is 1.0.0.

The compiler contains a versioned snapshot of `rut/src/lib.rs` at `src/rut_api.rs`. The two repositories can build independently. When changing the package API, synchronize the snapshot from the package manager checkout.

```powershell
.\scripts\sync-rut-api.ps1 -Source ..\rut\src\lib.rs
.\scripts\sync-rut-api.ps1 -Source ..\rut\src\lib.rs -Check
```

For a workspace containing `rut/`, omit `-Source`. Set `RUTTER_COMPILER` to the compiler path if the executables are not on PATH or side by side.

```powershell
cargo test --locked
if (Test-Path rut/Cargo.toml) { cargo test --manifest-path rut/Cargo.toml --locked }
```
