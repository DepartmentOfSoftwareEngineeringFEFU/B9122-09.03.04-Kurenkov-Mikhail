# rl-ats — RL trading agent lifecycle example

Demonstrates the full qflow task lifecycle with a tabular Q-learning agent
that is trained on synthetic OHLCV data, validated by backtesting, and then
deployed as a live execution task fed by a real-time bus generator.
A retrain pipeline orchestrates the full train → promote → backtest cycle
automatically. Two auxiliary analysis tasks (compare_backtests, depgraph)
complete the picture.

## Artifact and data lineage

```
datasets/test_dataset ─────────────────────────────────────────┐
    │                                                ▼
    └──► ml/train ──► ml/model ──► ml/backtest      │
                          │                          │
                          └──► ml/retrain_pipeline   │
                               (train+promote+btest) │
                                                     ▼
ml/generator ──► ohlcv/{symbol} (bus) ──► ml/execution
                                              (hot-swap ml/model:prod)
```

## Tasks

| Task | Consumes | Produces |
|------|----------|----------|
| `datasets/test_dataset` | params: bars, seed, volatility | artifact `datasets/test_dataset` (dataset.json) |
| `ml/train` | artifact `datasets/test_dataset:{dataset_version}` | artifact `ml/model` (model.json) |
| `ml/backtest` | artifact `ml/model:{model_version}`, artifact `datasets/test_dataset:{dataset_version}` | artifact `ml/backtest_result` (metrics.json) |
| `ml/generator` | params: symbol, count, interval_ms | bus topic `ohlcv/{symbol}`, run file `candles.ndjson` |
| `ml/execution` | bus topic `ohlcv/{symbol}`, artifact `ml/model:prod` (hot-swap) | run file `trades.ndjson` |
| `ml/retrain_pipeline` | params: dataset_version, episodes | nested train + backtest runs; promotes `ml/model:prod` |
| `ml/compare_backtests` | param: run_ids (comma-separated) | artifact `ml/comparison` (table) |
| `ml/depgraph` | artifact registry; param: focus (optional artifact prefix) | artifact `ml/depgraph` (graph.json) |

## Layout

```
agent/              shared Q-learning code (COPYed into train/backtest/execution images)
dataset/            OHLCV dataset generator task (qflow.yaml + Containerfile + run.py)
generator/          Rust realtime OHLCV feed → ohlcv/{symbol} bus + candles.ndjson
train/              Q-learning training → ml/model artifact
backtest/           greedy rollout on dataset → ml/backtest_result artifact
execution/          live trading on ohlcv/{symbol} bus, hot-swaps ml/model:prod
retrain_pipeline/   orchestrates train → promote prod → backtest (nested runs)
compare_backtests/  side-by-side metrics table for N backtest run_ids
depgraph/           artifact-version lineage graph
window-react/       one Vite project, per-task custom web components
```

## How to run the demo (in order)

### 1. Generate the dataset

Run `datasets/test_dataset` (release profile). This produces artifact `datasets/test_dataset` version 1
and sets the alias `prod`.

```
task: datasets/test_dataset
params: bars=100000, seed=42, volatility=0.015, alias=prod
```

### 2. Train the agent

Run `ml/train` (release profile). Downloads `datasets/test_dataset:prod`, trains for 50
episodes, pushes `ml/model` version 1.

```
task: ml/train
params: dataset_version=prod, episodes=50
```

### 3. Backtest

Run `ml/backtest` (release profile). Downloads both dataset and model, runs
greedy rollout, pushes `ml/backtest_result`.

```
task: ml/backtest
params: dataset_version=prod, model_version=prod
```

### 4. Live feed + execution

Start `ml/generator` and `ml/execution` concurrently with the same `symbol`.
The generator publishes candles to `ohlcv/{symbol}` and persists them to
`candles.ndjson` in the run dir. Execution subscribes to the bus, trades using
`ml/model:prod`, and hot-swaps the model when `prod` is promoted to a new
version.

```
task: ml/generator  params: symbol=demo, count=0, interval_ms=1000
task: ml/execution  params: symbol=demo
```

### 5. Retrain pipeline (automated)

Run `ml/retrain_pipeline` to re-run train → promote `ml/model:prod` → backtest
in a single orchestrated flow. Once done, any live execution task will
hot-swap to the new model version automatically.

```
task: ml/retrain_pipeline  params: dataset_version=prod, episodes=50
```

### 6. Analysis

- `ml/compare_backtests` with `run_ids=<id1>,<id2>` — side-by-side metrics.
- `ml/depgraph` — renders the artifact-version lineage graph in the task window.

## Shared agent code

`agent/` is the single source of truth for the RL logic (Q-table, feature
discretisation). `train/`, `backtest/`, and `execution/` share it verbatim:
each build sets `context: ../../..` (repo root) and the `Containerfile` does
`COPY examples/rl-ats/agent ./agent`, so all three images run identical code
with no duplication.

## Running tests locally

```bash
cd examples/rl-ats
python -m pytest agent compare_backtests depgraph
```
