# Design notes

Rutter aims for readable syntax, predictable execution, and ownership checks. The implementation uses a bytecode VM and generates Rust for native builds.

## Ownership

Int, Float, Bool, and Str are copyable. Lists and structs containing owned fields move on assignment, by-value calls, and returns. Printing, length checks, indexing, and comparisons can inspect values without moving them.

Shared borrows use `&` and mutable borrows use `&mut`. References are limited to function parameters and call arguments. A mutable borrow must be exclusive. A moved mutable variable can be assigned a new value. Branches conservatively merge move states.

## VM

The bytecode VM keeps locals and operands on one shared `Value` stack: a call
reserves the callee's locals in place above the caller's frame instead of
allocating a new vector per call. `Value` is a compact 16-byte enum; struct and
variant payloads are reference-counted behind `Rc`. Scalars are copied by value,
lists and structs containing owned fields move on assignment, and `copy_value`
creates a fresh payload only for copyable structs and variants.

After compilation, `src/optimize.rs` runs a peephole pass over each function's
bytecode. It fuses common `Load`/constant/binary-op sequences (including fused
`Store` forms) into superinstructions such as `LocalAssignConst`, `LocalConstOp`,
`LocalLocalOp`, `LocalChain`, `LocalSetConst`, `LocalSetLocal`, `LocalCopy`,
`LocalSetChain`, and `ConstOp`, while preserving jump-target boundaries and
remapping branch offsets. The pass then iterates constant folding (including
constant branches with `Jump`/`JumpIfFalse`/`JumpIfTrue`) and unreachable-code
pruning to a fixed point. Operations that would fail at runtime, such as
overflow or division by zero, are left in place so their errors still occur at
the original point. The pass changes only bytecode representation, not language
semantics.

### Superinstruction fusions

The optimizer applies the following fusions in a fixed-point loop:

- **`fuse_ops`**: Collapses `Load`/`ConstInt`/`binary`/`Store` sequences into
  `LocalAssignConst`/`LocalSetConst` (`locals[dst] = locals[src] <op> k`),
  `LocalAssignLocal`/`LocalSetLocal` (`locals[dst] = locals[a] <op>
  locals[b]`), `LocalConstOp`, and `LocalLocalOp`. `Load` followed by `Store`
  becomes `LocalCopy`.
- **`fuse_chains`**: Fuses a stack expression rooted in a local
  (`LocalConstOp`/`LocalLocalOp` followed by `ConstOp` or `Load`+binary
  updates) and its `Store` into a `LocalChain` or `LocalSetChain`
  superinstruction, reducing dispatch overhead.
- **`fuse_branch_ops`**: Fuses `Load`/`Load`/`Lt`/`JumpIfFalse` into a single
  `JumpIfCmpFalseLocal`/`JumpIfCmpFalseConst` that combines comparison and
  conditional jump.
- **`fuse_counted_loops`**: Fuses canonical `for` loops (`while iv < end {
  body; iv += 1}`) into a single `LocalCountedLoop` superinstruction. The body
  may read `iv` or `end`, update several locals, copy locals, and assign
  straight-line arithmetic expressions.
- **`LocalCountedLoop` fast path**: When all locals touched by the loop body
  are `Int` and every operation is arithmetic, the VM compacts them into a
  small dense `i64` vector and executes the loop without `Value` dispatch.
  Single-operation and single-chain loops are specialized into tight Rust
  loops with the arithmetic operator raised outside the iteration. Checked
  overflow and division-by-zero semantics are preserved exactly; other types
  fall back to the general `Value` path. Loops that can be proven bounded by
  the `verify` VM also keep per-iteration budget accounting.

### Formal verification

Rutter supports two verification modes:

**Bounded exhaustive testing** (`rutter verify <file> <fn> <min> <max>`): Checks
every integer input in `[min, max]` via the VM. Maximum 10,000 values per range,
100,000-instruction VM budget per input. Reports `passed`/`failed`/`incomplete`.

**Formal symbolic verification** (`rutter verify <file> <fn>`): Runs a custom
sound interval/constraint solver via symbolic execution over the complete
`i64` input domain. Checks `requires`/`ensures` contracts, overflow/division-by-zero
safety, and reports `passed`/`failed`/`incomplete`. Uses concrete VM execution
to validate counterexamples. Sound: never reports `passed` for an unsafe function.

Supported function subsets: one-Int-parameter non-generic functions with
`requires`/`ensures` contracts, straight-line code, conditionals, returns,
pure builtins, and constant-unrolled expressions. Loops, `match`, side effects,
and generics are reported as `incomplete`.

## Pattern matching

`match` works on enums and scalar values (`Int`, `Float`, `Bool`, `Str`).
Patterns support `_`, immutable bindings (`x:`), scalar literals (including
negative numeric literals), and exact enum variant patterns with field bindings
(`Option[Int].Some(n):`). Enum matches require every variant or a catchall arm;
`Bool` matches require both `true` and `false` or a catchall; other scalar
matches require a catchall. Duplicate variants/literals and mismatched literal
types are rejected, and bindings are scoped to their arm. The VM and native Rust
backend implement the same behavior.

## Generics and type inference

Generic functions are monomorphized per type-argument tuple. Type arguments may
be given explicitly (`identity[Int](x)`) or inferred from argument types,
including literals, local bindings, lists, references, `Option`/`Result`
constructors, and nested calls. Parameter shapes such as `List[T]`, `Option[T]`,
and `Result[T, E]` guide inference. Calls whose type parameters cannot be
determined from the arguments still require explicit type arguments. Built-in
`Option.Some(x)` and `Option.None`, and `Result.Ok(x)` and `Result.Err(x)`,
resolve to the concrete built-in enum from the expected type (annotation,
return type, assignment target, call parameter, or container element) or, for
`Option.Some`, from the payload type. Ambiguous shorthand constructors are
rejected with a request for an annotation; they are never left unresolved for
code generation. Built-in `Option`/`Result` payloads remain limited to scalar
types, and trait bounds, const generics, closures, and a separate SSA IR remain
future work.

## Design goals

Longer-lived references, slices, broader generic data structures, independent native code generation, and structured concurrency remain goals. Each change needs specified semantics and tests across the VM and native backend.
