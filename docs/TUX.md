# Tux: models as interpreted code

Tux is an AI-model runtime written in Rutter. A model is turned into TuxLang, a
small stack language, and executed by the Rutter VM. Models are not compiled.

## Files

| File | Role |
| --- | --- |
| `libs/tux/tux_ops.rt` | TuxLang interpreter (`tux_run`). |
| `libs/tux/tux_producer.rt` | Generates TuxLang from a model file and runs it. |
| `libs/tux/tux_tokenizer.rt` | Word-level tokenizer. |
| `libs/tux/tux_model.rt` | Hand-written TuxLang demo (weights set by hand). |
| `libs/tux/models/xor.tux` | XOR model with hand-set weights. |
| `libs/tux/models/bigram.tux` | Trained next-word model. |
| `scripts/train_tux_bigram.py` | Retrains `bigram.tux`. |

## Run

From the repository root (model paths are relative to it):

```sh
rutter run libs/tux/tux_producer.rt
```

It prints the four XOR results and then the sentence generated from `tux`.

## Model file format

```text
layer relu        # relu, tanh, sigmoid or none
row 1.0 1.0       # weights of one neuron, one line per neuron
row 1.0 1.0
bias 0.0 -1.0     # one value per neuron; ends the layer
```

## Instructions

| Instruction | Stack effect |
| --- | --- |
| `push <f>`, `vec <f...>` | push a value |
| `add`, `sub`, `mul`, `div` | `a b -> r` |
| `neg`, `relu`, `tanh`, `sigmoid`, `exp` | `a -> r` |
| `dot`, `concat` | `a b -> r` |
| `matvec <rows> <weights...>` | `x -> W x` |
| `softmax`, `argmax` | `a -> r` |
| `dup`, `swap`, `drop`, `print` | stack helpers |
| `save <name>`, `load <name>` | memory; loading an unknown name is an error |

## Limits

- Only MLP layers. No convolution, attention or n-dimensional tensors.
- No GPU and no training inside Tux.
- `bigram.tux` learned a single sentence, so it only continues that sentence.
- Weights are parsed from text on every run, so large models are slow.
- Reading source code from Python or other languages is a goal, not supported.
