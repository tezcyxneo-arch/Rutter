# Ports

Small Rutter ports of popular library ideas. Every `.rt` file under `libs/` is
checked and executed by the `all_library_ports_check_and_run` integration test.

## Core utilities

- `leftpad.rt` — port of the npm `left-pad` string padding helpers (`left_pad`, `right_pad`, `repeat`).
- `stats.rt` — port of simple-statistics-style integer helpers (`sum`, `mean_int`, `min_int`, `max_int`, `range_int`, `variance_scaled`).
- `listutil.rt` — port of lodash-style list helpers (`contains_int`, `index_of_int`, `reverse_int`, `take_int`, `drop_int`, `count_int`).
- `mathlib.rt` — port of common Python/C math helpers (`gcd`, `lcm`, `pow_int`, `factorial`, `is_prime`, `clamp`, `sign`).
- `algo.rt` — port of common algorithm utilities (`linear_search`, `binary_search`, `is_sorted`, `bubble_sort`, `unique_sorted`).
- `deque.rt` — port of common queue/stack helpers over lists (`queue_push`, `queue_pop_front`, `stack_push`, `stack_pop`).
- `ai.rt` — small AI/ML vector helpers (`mean_f`, `l1_distance`, `linear_score`, `predict_label`, `clamp01`).
- `metrics.rt` — small AI evaluation metrics (`mse`, `mae`, `accuracy`).

`dot`, `argmax`, `softmax`, `relu`, `sigmoid`, and `tanh` are compiler built-ins.
The AI ports use those built-ins directly instead of redefining them. `dot`,
`argmax`, and `softmax` borrow `List[Float]` arguments, so the caller keeps
ownership of its lists.

## AI framework ports

- `jax/` — JAX-style `lax`, `numpy`, `nn`, `linalg`, `scipy`, `random`, `functional`, and `tree_util` helpers.
- `rttorch/` — PyTorch-style tensors, autograd, neural-network ops, optimizers, data loading, serialization, audio, and utilities.
- `burn/` — Burn-style tensors, modules, layers, losses, optimizers, and training loops.
- `candle/` — Candle-style tensors, convolution, embeddings, datasets, and models.
- `tensorflow/` — TensorFlow/Keras-style tensors, layers, losses, metrics, optimizers, and saved models.
- `sklearn/` — scikit-learn-style linear models, preprocessing, metrics, and model selection.
- `langchain/` — LangChain-style prompts, chains, memory, retrievers, and document helpers.
- `transformers/` — Transformer configuration, attention, activations, generation, and tokenizer helpers.

## Tux: interpreted AI models

`tux/` contains a small model runtime interpreted directly by the Rutter VM, with
no compilation or native build step. See [docs/TUX.md](../docs/TUX.md).

- `tux/tux_ops.rt` — TuxLang stack interpreter (`tux_run`) with vector, activation, `dot`, `softmax`, `argmax`, and memory instructions.
- `tux/tux_model.rt` — tiny MLP model written in TuxLang, predicting the next token after `tiny`.
- `tux/tux_tokenizer.rt` — vocabulary, tokenize, encode, and decode helpers.

## Run

```powershell
./target/release/rutter.exe run libs/ai.rt
./target/release/rutter.exe run libs/metrics.rt
./target/release/rutter.exe run libs/jax/numpy.rt
./target/release/rutter.exe run libs/rttorch/autograd.rt
./target/release/rutter.exe check libs/jax/functional.rt
./target/release/rutter.exe run libs/tux/tux_model.rt
```

Run `cargo test --locked` to check and execute every port module.
