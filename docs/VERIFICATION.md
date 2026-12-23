# Contract verification

The `rutter verify` command supports two modes:

## Formal verification (`rutter verify <file.rt> <fn>`)

```powershell
rutter verify examples/contracts.rt square
```

This runs a **formal symbolic proof** over the complete `i64` input domain using
a custom sound interval/constraint solver. It checks `requires`/`ensures`
contracts, overflow/division-by-zero safety, and reports `passed`/`failed`/`incomplete`.

**Output JSON:**
```json
{
  "status": "passed/failed/incomplete",
  "proved": true/false,
  "method": "formal_symbolic",
  "domain": "all_i64",
  "function": "square",
  "input": <i64> | null,        /* only when failed */
  "obligations": <n>,           /* total number of proof obligations */
  "paths": <n>,                 /* number of execution paths */
  "reason": "<string>"          /* only when incomplete */
}
```

**Supported features:**
- Non-generic functions with one `Int` parameter
- `requires` and `ensures` contract predicates
- Straight-line code, conditionals (`if/elif/else`), and returns
- Pure built-in functions (`abs`, arithmetic)
- Constant-unrolled expressions (no run-time loops)
- Overflow and division-by-zero safety checks

**Reported as `incomplete` when:**
- The function uses unsupported features (loops, `match`, `break`/`continue`,
  side-effecting built-ins like `print`)
- The solver exhausts its node budget without reaching a conclusion

**Reported as `failed` when:**
- A counterexample input is found that violens a contract obligation
- The VM validates the counterexample (soundness via concrete execution)

## Bounded exhaustive testing (`rutter verify <file.rt> <fn> <min> <max>`)

```powershell
rutter verify examples/contracts.rt square -2 4
```

This checks every integer input in the inclusive range `[min, max]`
by running the function in the VM with a per-input instruction budget.
It assumes the VM is correct and does not prove unbounded properties or
compiler correctness.

**Output JSON:**
```json
{
  "status": "passed/failed/incomplete",
  "function": "square",
  "min": -2, "max": 4,
  "checked": <n>,   /* inputs that returned true */
  "skipped": <n>,   /* inputs that failed requires */
  "method": "bounded_exhaustive_vm"
}
```

**Maximum range:** 1 to 10,000 values (enforced at compile time).
**Per-input VM budget:** 100,000 instructions.

---

## Research context

- [Rattle](https://github.com/anthropics/rattle) explores proof obligations and
  AnTT.
- [Lean 4](https://lean-lang.org/papers/lean4.pdf) describes a proof-checking
  kernel.
- [QuickCheck](https://www.cs.utexas.edu/~hunt/FMCAD/fmcad11/papers/inv8.pdf)
  discusses property-based testing and counterexample shrinking.

Rutter generates genuine mathematical proofs via symbolic execution + custom
sound solver (not just VM testing). Counterexamples are validated by the VM for
soundness. Unbounded loops and side-effecting operations are reported as
`incomplete`, not unsoundly as `passed`.