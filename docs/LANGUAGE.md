# Language rules

This document defines the core Rutter language rules as implemented by the compiler. When behavior and this document disagree, behavior is a bug unless the change is intentional and documented.

## Syntax and structure

- Source files primarily use Rust-style blocks: `{ ... }` bodies, semicolons
  terminating statements, `//` line comments, and `//!`/`///` doc comments.
- The legacy indentation syntax (`:` after a header, indentation-delimited
  blocks, `#` comments) is still accepted for compatibility.
- Top-level items are `fn`, `pub fn`, `struct`, `enum`, `impl`, `trait`,
  `extern` declarations, `use`/`mod` declarations, and `test "name" { ... }`
  blocks.
- `main` is the program entry point for `run`/`build`.
- Statements include `let`, assignment and compound assignment, `if`/`elif`/
  `else`, `while`, `for` (range and list), `match`, `return`, `break`,
  `continue`, `pass`, and expression statements.
- `pub` is accepted on functions, structs, and enums for package/library code.
- No-capture lambdas use `|x: Int| -> Int { ... }` and have the type
  `Fn(Int) -> Int`; they can be stored in variables and called indirectly.
- Literals include integers, floats, strings with escapes, Booleans, lists,
  tuples, struct literals, and enum variants.

## Types

Built-in types:

- `Int` — 64-bit signed integer.
- `Float` — 64-bit floating point.
- `Bool` — `true` or `false`.
- `Str` — UTF-8 string value.
- `Unit` — the empty/statement result type.
- `List[T]` — owned growable list.
- `Box[T]` — heap box for recursive data (`box_new(value)` / `unbox(box)`).
- `(T1, T2, ...)` — tuples, accessed with `.0`, `.1`, ...; a one-element tuple
  needs a trailing comma.
- `Fn(T1, ...) -> R` — no-capture function value.
- `HashMap[K, V]` — built-in hash map created with `map_new()`.

User-defined types:

- `struct` — named product type with typed fields.
- `enum` — sum type with typed variant payloads.
- Generic structs, enums, and functions are monomorphized; type arguments can
  often be inferred from arguments and expected result types. A generic function
  can also be called explicitly, e.g. `pick_res[Int](...)`.
- `impl` blocks attach methods to a struct; `self` is an explicit reference
  parameter (`self: &T` or `self: &mut T`). `trait` declarations describe
  required methods and `impl Trait for Type` validates that the methods exist.

Built-in result types:

- `Option[T]` — either `Some(T)` or `None`.
- `Result[T, E]` — either `Ok(T)` or `Err(E)`.
- `Option`/`Result` payloads currently support `Int`, `Float`, `Bool`, and `Str`.
- Explicit construction uses the concrete type, for example
  `Option[Int].Some(3)`, `Option[Int].None`, `Result[Int, Str].Ok(3)`, and
  `Result[Int, Str].Err("failed")`.
- The shorthand constructors `Option.Some(x)`, `Option.None`, `Result.Ok(x)`,
  and `Result.Err(x)` infer the concrete type from context: a `let` annotation,
  function return type, assignment target, call/method argument, or struct,
  tuple, list, or `Box` element. `Option.Some(x)` also infers its payload type
  from `x`.
- `Option.None`, `Result.Ok(x)`, and `Result.Err(x)` have no payload type
  inference on their own; using them without a matching expected type is a
  compile-time error. Add an annotation such as `let x: Option[Int] = Option.None`.
- `match` handles `Option`/`Result` via patterns such as
  `Option[Int].Some(n)`, `Option[Int].None`, `Result[Int, Str].Ok(n)`, and
  `Result[Int, Str].Err(e)`.
- `?` propagates `None` from an `Option[T]` or `Err` from a `Result[T, E]` when
  the enclosing function returns a matching `Option`/`Result` type.

References are parameter/borrow types:

- `&T` — shared borrow.
- `&mut T` — mutable borrow.

References are not general stored value types; borrows are created in calls/expressions such as `&x`, `&mut x`, and `&mut obj.field`.

## Operators and assignment

From lowest to highest precedence (all binary operators in a level are
left-associative):

1. `or`
2. `and`
3. `==`, `!=`, `<`, `<=`, `>`, `>=`
4. `|` (bitwise OR)
5. `^` (bitwise XOR)
6. `&` (bitwise AND)
7. `<<`, `>>` (shifts)
8. `+`, `-`
9. `*`, `/`, `%`
10. unary `-`, `!`/`not`

- Arithmetic `+`, `-`, `*`, `/`, `%` work on `Int` (checked overflow and
  division-by-zero errors), and `+`, `-`, `*`, `/` also work on `Float`.
  `+` also concatenates two `Str` values.
- Comparisons return `Bool`. `&&`/`||` and `and`/`or` combine `Bool` values
  with short-circuit evaluation.
- Bitwise `&`, `|`, `^` and shifts `<<`, `>>` require `Int` operands on both
  sides and produce `Int`. Shift counts must be in `0..=63`; an out-of-range
  shift is a runtime error with message `Shift amount out of range (expected
  0..63)`. `<<` uses wrapping bit shifts and `>>` is arithmetic (sign
  extending).
- Compound assignments: `=`, `+=`, `-=`, `*=`, `/=`, `%=`, `&=`, `|=`, `^=`,
  `<<=`, `>>=`. `+=` works on `Int`, `Float`, and `Str`; `-=`, `*=`, `/=` work
  on `Int` and `Float`; `%=`, bitwise, and shift compounds require `Int`.
- Compound assignments work on variables and lvalue targets such as
  `xs[i]`, `obj.field`, and nested fields.

## Variables and mutability

- `let name = expr` creates an immutable binding.
- `let mut name = expr` creates a mutable binding.
- Assigning to an immutable binding is a compile-time error.
- Types are checked statically. An annotation must match the inferred/assigned type.

## Ownership

Rutter uses move semantics for owned non-copy values.

- Copy-like scalar values (`Int`, `Float`, `Bool`) can be used after assignment/passing as usual.
- Owned values (`Str`, `List[T]`, structs, enums) are moved when passed by value or assigned in a way that transfers ownership.
- After a move, the original binding cannot be used again (compile-time error).
- A moved binding may be reinitialized by assignment if it is mutable (for example `xs = [1]`).

Example (error):

```rutter
fn main() {
    let xs = [1, 2];
    let ys = xs;
    print(xs); // error: xs was moved
}
```

Branches that always `return` do not contribute moved bindings to the merge
point after an `if` or `match`. Branches that can fall through still merge
their moves conservatively.

## Borrowing and lifetimes

Rutter borrows are lexical and scope-checked at compile time. There are no user-written lifetime parameters.

### Borrow rules

- `&x` creates a shared borrow.
- `&mut x` creates a mutable borrow.
- A borrow may only target a variable or a struct field (`&obj.field`, `&mut obj.field`).
- While a value is borrowed, it cannot be moved.
- While a shared borrow is active, the value cannot be mutably borrowed or mutated through conflicting access.
- While a mutable borrow is active, no other shared or mutable borrow of the same value is allowed.
- Mutable borrows require the original binding/field to be mutable.

### Lifetime model

- A borrow's lifetime is lexical: it lasts for the scope of the call/expression that created it.
- Rutter does not support returning references from functions.
- References are restricted to function parameters / call-site borrowing; they cannot be stored as general owned data.
- Because references cannot escape through returns or owned storage, dangling references are rejected by the type/borrow rules.

Example (error):

```rutter
fn push_one(xs: &mut List[Int]) {
    push(xs, 1);
}

fn main() {
    let xs = [1];
    let r = &xs;
    push_one(&mut xs); // error: mutable/shared borrow conflict
    print(r);
}
```

## Functions and methods

- Functions declare parameter and return types: `fn f(x: Int) -> Int { ... }`.
- A missing return on a non-`Unit` path is a compile-time error.
- Methods are declared in `impl` blocks or as functions with a `self` parameter
  and called with field-call syntax (`obj.method(...)`).
- `self` must be an explicit reference parameter (`self: &T` or `self: &mut T`).

## Modules and packages

- `use name` loads `name.rt` next to the current file, or `name/mod.rt` if that
  does not exist, and merges its items into the program. Nested modules are
  loaded recursively; cycles are rejected with a `Module cycle` error.
- Modules can import built-in standard modules: `math`, `stats`, `fs`, `time`,
  `json`, and `net` (for example `use math` then `pow_int(...)`).
- A module's own `fn main` is ignored when imported; the root file's `main`
  runs. Works with both brace-style and indentation-style `main`.
- Package manifests (`Rutter.toml`) and dependencies are handled by the
  companion `rut` package manager.

## Built-in list, string, HashMap, math, and AI helpers

- `not expr` and `!expr` negate a `Bool` at the same precedence. `!=` remains
  the inequality operator.
- `len(x)` returns the length of a `Str` or `List`. `str(x)` converts supported
  values to `Str`.
- `push(xs, value)` appends to a mutable list. `pop(xs)` removes and returns
  the last element; popping an empty list is a runtime error.
- `list_insert(xs, index, value)` inserts before `index` (`0` through `len`);
  `list_remove(xs, index)` removes and returns the element at `index`.
- `list_reverse(xs)`, `list_swap(xs, i, j)`, `list_clear(xs)`, and
  `list_extend(xs, ys)` mutate the list in place. `list_extend(xs, xs)`
  duplicates the list safely.
- `list_slice(xs, start, end)` returns a new list. Negative indices count from
  the end, indices are clamped to `[0, len]`, and `end < start` yields `[]`.
- `list_contains(xs, value)` returns a `Bool` and `list_index_of(xs, value)`
  returns the first matching index or `-1`.
- `str_join(parts, sep)` joins a `List[Str]` with separator `sep`; an empty
  list produces `""`.
- String helpers: `str_contains`, `str_starts_with`, `str_ends_with`,
  `str_replace`, `str_trim`, `str_split`, `str_lower`, `str_upper`,
  `str_slice(s, start, end)`, `str_repeat(s, count)` (count must be
  non-negative), and `str_chars(s)` returning `List[Str]`.
- `clone(value)` explicitly clones an owned value; `box_new(value)` and
  `unbox(box)` wrap and unwrap `Box[T]`.
- HashMap helpers: `map_new()`, `map_put(m, key, value)`, `map_get(m, key)`,
  `map_get_or(m, key, default)` (returns the value or default without inserting),
  `map_has(m, key)`, `map_remove(m, key)`, `map_len(m)`, `map_keys(m)`,
  `map_values(m)`, and `map_clear(m)`. Mutation (`map_put`, `map_remove`,
  `map_clear`) requires a mutable variable, mutable struct field, or `&mut`
  reference. Lookup-oriented helpers borrow their map argument.
- Conversion/numeric helpers: `to_int`, `to_float`, `abs`, `sqrt`,
  `floor`, `ceil`, `round`, `pow`, `min`, `max`.
  `sqrt` takes `Float` and rejects negative inputs at runtime.
- List mutation requires a mutable variable, mutable struct field, or `&mut`
  reference. Index bounds are strict at runtime: `list_insert` accepts
  `0..=len`; removal and swapping accept `0..len` with non-negative indices.
- `list_slice`, `list_contains`, `list_index_of`, and `str_join` borrow their
  list and value/separator arguments and do not move them.
- AI helpers: `relu`, `sigmoid`, and `tanh` transform a `Float`; `dot`,
  `argmax`, and `softmax` take `List[Float]` arguments by borrow and do not move
  the caller's list.
- File, time, JSON, and network helpers include `read_text(path)`,
  `write_text(path, text)`, `unix_ms()`, `json_field(text, key)`, and
  `http_get(url)`.
- Diagnostics: `panic(message)` aborts with a message; `assert(condition)`
  requires a `Bool`.
- Built-in names cannot be redefined by user functions. The JavaScript and C
  backends reject built-ins outside their supported subsets.

## Control flow

- `if` conditions must be `Bool`.
- `for` iterates over ranges (`0..n`) and lists.
- `while` repeats while condition is `Bool`.
- `match` must be exhaustive for the matched enum/shape; patterns support
  wildcards, bindings, literals, and enum variants with payload bindings.

## Contracts and verification

- `requires(expr)` states a precondition.
- `ensures(expr)` states a postcondition; `result` refers to the return value.
- Runtime checks enforce contracts during execution.
- `rutter verify <file.rt> <fn>` performs formal symbolic proof for supported one-`Int` functions.
- `rutter verify <file.rt> <fn> <min> <max>` performs bounded exhaustive VM checking. An `incomplete` result is not a pass; see [verification](VERIFICATION.md).

## Backends

- `rutter run` executes bytecode in the built-in VM.
- `rutter build` packages the standalone Rutter VM runtime with compiled
  bytecode appended, without invoking `rustc` or another compiler. Executing
  the built file runs the embedded bytecode directly.
- `rutter build-lib` compiles scalar functions to a C ABI shared library using
  the C backend.
- `rutter emit-c` / `rutter build-c` target a C11 scalar subset with runtime
  helpers for checked arithmetic and shifts (`rtr_shl`/`rtr_shr`).
- `rutter build-js` targets a JavaScript subset (BigInt integers, exported
  functions) used by the desktop projects.

## Errors

Compiler/runtime diagnostics are designed to be actionable:

- clear message (`error: ...`)
- source location and caret
- `help:` hint when a common fix is known

The goal is Python-like clarity with Rust-like safety.

Math built-ins on `Float`: `sqrt`, `exp`, `ln`, `sin`, `cos`, `pow`, `tanh`, `sigmoid`, `relu`. These names cannot be redefined by user functions.
