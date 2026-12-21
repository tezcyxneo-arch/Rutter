# Contract verification

```powershell
rutter verify examples/contracts.rt square -2 20
```

The command runs a non-generic function with one Int parameter and an `ensures` contract over an inclusive range. Inputs that fail `requires` are skipped. The maximum range is 10,000 values, with a 100,000-instruction VM budget per input. External functions and side-effecting built-ins are unsupported during verification.

The command emits one JSON report. `passed` means all eligible inputs passed. `failed` identifies the first failing input. `incomplete` indicates a budget limit, unsupported operation, or no eligible input. Only a pass exits successfully. Parse and type errors go to stderr.

This is bounded exhaustive testing. It assumes the VM is correct and does not prove unbounded properties or compiler correctness. AI agents can inspect the JSON and reproduce counterexamples. Human review and repeatable tests remain necessary.

## Research context

- [Rattle](https://github.com/anthropics/rattle) explores proof obligations and AnTT.
- [Lean 4](https://lean-lang.org/papers/lean4.pdf) describes a proof-checking kernel.
- [QuickCheck](https://www.cs.utexas.edu/~hunt/FMCAD/fmcad11/papers/inv8.pdf) discusses property-based testing and counterexample shrinking.

Rutter does not yet generate mathematical proofs or shrink randomized counterexamples. Proof-based verification needs a formal model of integer overflow and execution semantics.
