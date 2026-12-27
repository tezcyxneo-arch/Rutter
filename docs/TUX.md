# Tux: models as interpreted code

Tux is a small AI-model runtime written in Rutter. It treats a model as a
program in a tiny stack language (TuxLang) and executes that program with an
interpreter, without compiling the model or generating a native binary.

The idea is simple: just as a scripting language runs source code directly,
Tux runs model weights and operations directly from text. Editing a weight or
an architecture line means editing a TuxLang line; there is no code generation
step, no `rustc` invocation, and no separate model compiler.

## Files

| File | Role |
| --- | --- |
| `libs/tux/tux_ops.rt` | TuxLang interpreter: stack machine, tensor helpers, instruction dispatch, `tux_run`. |
| `libs/tux/tux_model.rt` | Tiny next-token MLP written as TuxLang source and executed by `tux_run`. |
| `libs/tux/tux_tokenizer.rt` | Toy word-level tokenizer (`tux_tokenize`, `tux_encode`, `tux_decode`). |

## How execution works

`tux_run(source: Str) -> List[List[Float]]` creates an empty operand stack and
an empty `HashMap[Str, List[Float]]` memory, then reads the source line by
line. Blank lines and lines starting with `#` are skipped. Every other line
must be one TuxLang instruction. Values are always `List[Float]`: a scalar is a
one-element vector and a tensor is a longer vector.

The interpreter itself runs on the normal Rutter bytecode VM. The model is
data passed to `tux_run`, not a compiled artifact.

### Instruction set

| Instruction | Stack effect | Meaning |
| --- | --- | --- |
| `push <f>` | `-> [f]` | Push a scalar as a one-element vector. |
| `vec <f...>` | `-> [f...]` | Push a dense vector. |
| `add`, `sub`, `mul`, `div` | `a b -> r` | Element-wise operation with scalar/length-1 broadcasting. |
| `neg` | `a -> -a` | Negate every element. |
| `relu`, `tanh`, `sigmoid`, `exp` | `a -> r` | Element-wise activation/function. |
| `dot` | `a b -> [dot(a,b)]` | Dot product; lengths must match. |
| `softmax` | `a -> p` | Numerically stable softmax. |
| `argmax` | `a -> [index]` | Index of the largest element (as a Float). |
| `concat` | `a b -> a++b` | Concatenate two vectors. |
| `dup` | `a -> a a` | Duplicate the top of the stack. |
| `swap` | `a b -> b a` | Swap the two top values. |
| `drop` | `a ->` | Discard the top value. |
| `save <name>` | `a ->` | Pop a value into memory. |
| `load <name>` | `-> a` | Push a value from memory (empty vector if absent). |
| `print` | `a -> a` | Print the top value without popping it. |

Unknown instructions and malformed operations raise runtime errors from the
interpreter (`panic("tux: ...")`).

### Demo model

`libs/tux/tux_model.rt` defines a tiny next-token MLP for the previous token
`tiny`. Its input feature vector is `[0.0, 0.0, 1.0]`. Four hidden units apply
`relu(W1 * x + b1)`; their outputs are concatenated into a four-wide vector
`h`. An output layer computes three logits for `[model, runs, from]`, then
`softmax` produces probabilities. The model source is stored as text and
passed to `tux_run` at runtime.

Running the demo:

```powershell
.\target\release\rutter.exe run libs/tux/tux_model.rt
```

Expected output:

```text
[0.05490435222836687, 0.8210570709111877, 0.1240385768604455]
next token id: 1
next token: runs
confidence: 0.8210570709111877
```

The other demos show the interpreter and tokenizer independently:

```powershell
.\target\release\rutter.exe run libs/tux/tux_ops.rt
.\target\release\rutter.exe run libs/tux/tux_tokenizer.rt
```

`tux_ops.rt` prints `[1.5, 2.0, 2.0]`, `[6.0]`, and `stack depth: 2`.
`tux_tokenizer.rt` prints `tokens: [2, 3, 4, 5, 6]` and
`decoded: tux is a tiny model`.

The same behavior is checked by the
`tux_interpreted_model_runs_without_compilation` integration test.

## Why no compilation?

Compilation is an optional optimization, not a requirement for defining a
model. Tux deliberately keeps the model in a human-readable instruction form so
that:

- weights and topology can be inspected and changed like source code;
- the runtime is small enough to audit and extend in pure Rutter;
- experiments do not need a native toolchain or per-model build step;
- model execution exercises the same interpreter path everywhere, which makes
  behavior easy to reproduce and test.

This mirrors how interpreted programming languages trade ahead-of-time speed
for direct execution and flexibility. A future compiled path could be added as
an optimization, but it is not needed to run Tux models.

## Current scope and limitations

- Tux is a teaching/demo runtime, not a full LLM engine. The demo is a tiny
  hand-written MLP with three output classes and a toy vocabulary.
- All values are dense `List[Float]` vectors; there is no general n-dimensional
  tensor shape system, GPU backend, or quantized format yet.
- There is no training/backpropagation in TuxLang yet; weights are written
  directly in the model source.
- Tokens are split on spaces with punctuation stripping in the toy tokenizer.
- `tux_run` collects printed values and the final stack as its result; it does
  not stream tokens or cache attention state.

Likely next steps are larger tensor helpers, a small training/optimizer
instruction subset, a real tokenizer, optional weight files loaded with
`read_text`, and eventually a self-hosted interpreter written in Rutter.

## ✅ Working features (var)

- `tux_run` executes TuxLang source without compile step
- MLP model with next-token prediction (3 output classes)
- ReLU, softmax, argmax activations/instructions
- `dot` product instruction
- `concat` instruction for combining vectors
- `save`/`load` memory operations
- Toy word-level tokenizer (`tux_tokenize`, `tux_encode`, `tux_decode`)
- Integration test `tux_interpreted_model_runs_without_compilation`

## 🚫 Not yet supported (target goals)

- Reading model source from Python or other external language pipelines
- GPU acceleration or n-dimensional tensor support
- Training/backpropagation of model weights
- Quantized number formats
- General n-dimensional tensor shape system
- Real LLM engine capabilities

## Tux producer

A producer module (`libs/tux/tux_producer.rt`) generates TuxLang source
from layer configuration data. The producer creates the same model structure
as `libs/tux/tux_model.rt` with ReLU activations. The produced source can be
run via `tux_run` without any compile step. XOR and parity model variants
are supported by modifying the input vector in the produced source.