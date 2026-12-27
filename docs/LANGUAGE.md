# Language rules

This document defines the core Rutter language rules as implemented by the compiler. When behavior and this document disagree, behavior is a bug unless the change is intentional and documented.

## Syntax and structure

- Source files use indentation-based blocks. A block starts after `:` and ends when indentation returns.
- Top-level items are functions, structs, enums, and `import` declarations.
- `main` is the program entry point for `run`/`build`.
- Statements include `let`, assignment, `if`/`elif`/`else`, `for`, `while`, `match`, `return`, `break`, `continue`, and expression statements.

## Types

Built-in types:

- `Int` — 64-bit signed integer.
- `Float` — 64-bit floating point.
- `Bool` — `true` or `false`.
- `Str` — UTF-8 string value.
- `List[T]` — owned growable list.

User-defined types:

- `struct` — named product type with typed fields.
- `enum` — sum type with typed variant payloads.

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
- `?` propagates `None` from an `Option[T]` or `Err` from a `Result[T, E]` when
  the enclosing function returns a matching `Option`/`Result` type.

References are parameter/borrow types:

- `&T` — shared borrow.
- `&mut T` — mutable borrow.

References are not general stored value types; borrows are created in calls/expressions such as `&x`, `&mut x`, and `&mut obj.field`.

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
fn main():
    let xs = [1, 2]
    let ys = xs
    print(xs)   # error: xs was moved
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
fn push_one(xs: &mut List[Int]):
    push(xs, 1)

fn main():
    let xs = [1]
    let r = &xs
    push_one(&mut xs)  # error: mutable/shared borrow conflict
    print(r)
```

## Functions and methods

- Functions declare parameter and return types: `fn f(x: Int) -> Int:`
- A missing return on a non-`Unit` path is a compile-time error.
- Methods are declared as functions with a `self` parameter and called with field-call syntax (`obj.method(...)`).
- `self` must be an explicit reference parameter (`self: &T` or `self: &mut T`).

## Built-in list, string, and math helpers

- `not expr` and `!expr` negate a `Bool` at the same precedence. `!=` remains
  the inequality operator.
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
- List mutation requires a mutable variable, mutable struct field, or `&mut`
  reference. Index bounds are strict at runtime: `list_insert` accepts
  `0..=len`; removal and swapping accept `0..len` with non-negative indices.
- `list_slice`, `list_contains`, `list_index_of`, and `str_join` borrow their
  list and value/separator arguments and do not move them.
- `relu`, `sigmoid`, and `tanh` transform a `Float`.
- `dot`, `argmax`, and `softmax` take `List[Float]` arguments by borrow and do
  not move the caller's list.
- Built-in names cannot be redefined by user functions. The JavaScript and C
  backends reject built-ins outside their supported subsets.

## Control flow

- `if` conditions must be `Bool`.
- `for` iterates over ranges and lists.
- `while` repeats while condition is `Bool`.
- `match` must be exhaustive for the matched enum/shape.

## Contracts and verification

- `requires(expr)` states a precondition.
- `ensures(expr)` states a postcondition; `result` refers to the return value.
- Runtime checks enforce contracts during execution.
- `rutter verify <file.rt> <fn>` performs formal symbolic proof for supported one-`Int` functions.
- `rutter verify <file.rt> <fn> <min> <max>` performs bounded exhaustive VM checking.

## Errors

Compiler/runtime diagnostics are designed to be actionable:

- clear message (`error: ...`)
- source location and caret
- `help:` hint when a common fix is known

The goal is Python-like clarity with Rust-like safety.
