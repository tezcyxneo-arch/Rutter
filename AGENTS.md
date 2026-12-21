# Rutter contribution guide

The compiler is written in Rust. Language examples are in `examples/`, and end-to-end tests are in `tests/cli.rs`. The `rut/` directory is a separate project.

After changes, run `cargo test --locked` and `cargo fmt --check`. Run the same commands in `rut/` when changing the package manager. Add positive and negative examples when language behavior changes.

Use `rutter verify <file.rt> <function> <min> <max>` to check contracts over a bounded range. An `incomplete` result is not a pass. Record the limits and commands in change descriptions. See [verification](docs/VERIFICATION.md).
