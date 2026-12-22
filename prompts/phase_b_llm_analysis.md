# Post-Phase-B LLM Analysis Prompt: Anomaly Input Families & Verified SVG Generation

Use the prompt below with an agentic LLM that has read/write access to this repository and CLI access (either via `podman`/`docker` with the `k-server-anomalies` image or a local Rust `1.100.1` toolchain) after Phase B (`generalize`) has populated `witnesses_generalized/` and `reports_generalized/`.

---

````markdown
You are analyzing the deterministic Phase B outputs of the `k-server-anomalies` exact-arithmetic simulator to construct **parameterized input families** that generalize every discovered Belady-like anomaly, explain the mathematical rationale and construction rules for each family, generate concrete sample witnesses (including sufficiently long inputs whenever added cost Δ grows with input length), and verify them by rendering their step-by-step metric-embedded SVG traces using the repository's `report` CLI.

## 1. Required Context — Read These Files First

Before designing any families or writing output files, inspect:
1. `README.md` and `PLAN.md` — formal definitions, exact-arithmetic rules, laziness, deterministic tie-breaking (lowest server index), initial configuration regimes (`colocated` vs. `distinct_nested`), metric axioms, canonical JSON witness schema (`PLAN.md §6.3`), and SVG trace specification (`PLAN.md §6.4`).
2. `reports_generalized/summary.md` (and `reports_generalized/GENERALIZED_ANOMALIES.md` if present) — overview of all Phase B witnesses, cost ratios $\rho$, additive differences $\Delta$, perturbation tags (`strict` vs. `tie_dependent`), and cycle detections.
3. `witnesses_generalized/*.json` — exact Phase B metric specifications, initial configurations, request sequences, and step-by-step traces.
4. (As needed) `src/algo/` and `src/report/trace.rs` to verify exact algorithm edge-case rules (e.g., Lazy DC virtual-server blocking, Balance($\alpha$) cumulative-cost scoring, WFA initialization, FIFO/LRU colocated warm-up, Harmonic exact `BigRational` DP) and exact replay validation requirements.

## 2. Analytical & Generative Objectives

### A. Construct Parameterized Input Families (Rules + Rationale)
For every `(algorithm, metric_family)` pair that exhibits a Belady-like anomaly in Phase B—covering `fifo`, `greedy`, `lazy-dc`, `balance`, `balance2`, `wfa`, and `harmonic` across their applicable metrics (`uniform`, `line`, `tree`, `general`)—abstract the concrete Phase B witnesses into clean, general **parameterized input families**.

- **Explicit Unbounded-Cycle Check for Bounded-Length Pairs:** Phase B's algorithmic cycle search explores the reachable state graph of each fixed Phase A/B witness metric, so a pair whose Phase B witness only optimizes a short-sequence ratio (e.g., a 2-step overshoot) may still admit an `unbounded_cycle` on a different parameterized geometry (such as a two-cluster `[0, g, D, D+g]` line or tree). Therefore, for **every** `(algorithm, metric_family)` pair where Phase B only produced a `bounded_length_weight_scaling` witness (no `cycle_ext`), explicitly investigate whether an `unbounded_cycle` family also exists for that `(algorithm, metric_family)`:
  - If an `unbounded_cycle` exists (even if `tie_dependent` or requiring a different metric topology such as a two-cluster line/tree), construct, instantiate with a sufficiently long sample (`witnesses_llm/<id>.json`), and verify it alongside the bounded-length family.
  - If no unbounded cycle exists (e.g., `harmonic` absorbing into a local cluster over a finite horizon, or a proven impossibility), briefly explain why in that pair's section.

For each input family, provide:
1. **Identity & Classification:**
   - Family name, `(algorithm, metric_family)`, `init_mode` (`colocated` or `distinct_nested`), and perturbation robustness (`strict` vs. `tie_dependent`).
   - Growth class:
     - **`unbounded_cycle`**: $\Delta(\sigma) = \text{cost}_{k+1}(\sigma) - \text{cost}_k(\sigma)$ grows linearly and without bound with $|\sigma|$ via a repeatable positive-$\Delta$ state cycle.
     - **`unbounded_horizon`**: $\Delta(\sigma)$ grows with $|\sigma|$ over an extending horizon without exact finite-state cycle closure (e.g., Harmonic exact probability distribution).
     - **`bounded_length_weight_scaling`**: Finite-length anomaly where $\Delta$ and/or $\rho$ scale with metric weights $W$ (or $k$) rather than $|\sigma|$.
2. **Formal Construction Rules:**
   - **Metric space $(M, d)$:** Parameterized vertex count $n$, exact integer coordinates (for `line`), weighted edges (for `tree`), or distance matrix / graph weights (for `general`), together with the exact parameter inequalities required for the anomaly to hold (e.g., $W > \dots$, $k \ge \dots$).
   - **Initial configurations:** Parameterized $S_k^{(0)}$ and $S_{k+1}^{(0)}$ adhering strictly to `colocated` (all servers at origin $o$) or `distinct_nested` ($S_{k+1}^{(0)} = S_k^{(0)} \cup \{p\}$ with $p \notin S_k^{(0)}$).
   - **Request sequence $\sigma$:** Structural formula (e.g., setup prefix $\pi$ followed by $r$ repetitions of a positive-$\Delta$ cycle $\gamma$: $\sigma(r) = \pi \cdot \gamma^r$, or horizon sequence $\sigma_T$, or fixed-length weighted sequence).
3. **Mathematical Rationale & Mechanism:**
   - Explain *why* adding the $(k+1)$-th server strictly increases total cost: identify the divergence step, the internal state mechanism causing the penalty (e.g., FIFO queue phase desynchronization, Greedy tie-break/capture trap, Lazy DC virtual-server blocking/overshoot, Balance($\alpha$) cumulative-cost debt, WFA work-function offset, Harmonic inverse-distance probability split), and why the family is `strict` or `tie_dependent`.
   - If a `(algorithm, metric_family)` pair has both a `strict` core family and a higher-ratio `tie_dependent` edge-case family, document both and clearly distinguish them.
4. **Exact / Asymptotic Cost Behavior:**
   - Give closed-form formulas (or exact recurrences / asymptotic limits) for $\text{cost}_k$, $\text{cost}_{k+1}$, $\Delta$, and $\rho$ as functions of the family parameters ($W$, $k$, $r$ or $|\sigma|$).

### B. Generate Concrete Sample Witnesses (with Sufficiently Long Inputs for Growing-$\Delta$ Families)
For **every** constructed input family, instantiate a concrete sample witness JSON file in `witnesses_llm/<witness_id>.json`:
- **For `unbounded_cycle` and `unbounded_horizon` families (where $\Delta$ grows with $|\sigma|$):**
  - Generate a **sufficiently long input** that unmistakably demonstrates sustained growth in $\Delta(t)$ with input length in the rendered SVG's cumulative cost strip and step trace:
    - For deterministic cycles: include the setup prefix plus enough cycle repetitions (typically $r \ge 4\text{--}6$ repetitions, or $|\sigma| \approx 24\text{--}48$ steps, while keeping the SVG readable—avoid trivially short 1–2 repetition snippets and avoid needlessly massive 300-step traces).
    - For `harmonic` horizon extensions: choose a length (e.g., $12\text{--}20$ steps) that clearly exhibits sustained expected-cost $\Delta(t)$ growth while keeping exact `BigRational` DP fast and readable.
- **For `bounded_length_weight_scaling` families:**
  - Instantiate clean, human-readable integer parameters (e.g., clean weights like $W = 20$ or $W = 100$ rather than noisy heuristic-search artifacts) that clearly illustrate the family rule and approach the theoretical ratio behavior.
- **Naming convention:** Use descriptive, unique IDs such as `llm_<algo>_<metric>_k<k>_<family_slug>` (matching filename `witnesses_llm/<id>.json`).

## 3. Machine-Readable Output Schema & Strict Replay Contract

Every file in `witnesses_llm/<id>.json` must deserialize into the repository's `Witness` struct (`src/search/mod.rs`, `PLAN.md §6.3`):

```json
{
  "id": "llm_balance_line_k1_alternating_cycle",
  "algorithm": "balance",
  "metric": {
    "kind": "line",
    "n": 4,
    "distances": [[0, 1, 101, 102], [1, 0, 100, 101], [101, 100, 0, 1], [102, 101, 1, 0]],
    "coordinates": [0, 1, 101, 102]
  },
  "k": 1,
  "init_mode": "distinct_nested",
  "initial_k": [1],
  "initial_k1": [1, 0],
  "sequence": [3, 2, 0, 1, ...],
  "metrics": {
    "cost_k": "...",
    "cost_k1": "...",
    "ratio": "...",
    "additive_diff": "...",
    "per_request_diff": "...",
    "normalized_diff": "..."
  },
  "tie_break_tag": "strict",
  "cycle_detected": true,
  "seed": 0,
  "trace": [
    {
      "step": 1,
      "request": 3,
      "servers_k": [3],
      "step_cost_k": "101/1",
      "servers_k1": [3, 0],
      "step_cost_k1": "101/1"
    }
  ]
}
```

### Critical Schema & Validation Rules (Enforced by `report` / `replay_visual_trace`)
1. **`algorithm`**: Must be one of `"fifo"`, `"lru"`, `"greedy"`, `"lazy-dc"`, `"balance"`, `"balance2"`, `"wfa"`, `"harmonic"`.
2. **`metric`**:
   - `kind`: `"uniform"`, `"line"`, `"tree"`, or `"general"`.
   - `distances`: exact $n \times n$ integer matrix satisfying identity ($d(u,u)=0$, $d(u,v)>0$ for $u \neq v$), symmetry, and triangle inequality.
   - If `kind == "line"`: MUST include `"coordinates"` (length $n$, strictly increasing integers starting at `0`, consistent with `distances`).
   - If `kind == "tree"`: MUST include `"edges"` (`[[u, v, w], ...]`, $n-1$ undirected positive-weight edges forming a connected tree consistent with `distances`).
   - Omit `coordinates` and `edges` when not applicable.
3. **`init_mode`, `initial_k`, `initial_k1`**:
   - `init_mode`: `"colocated"` or `"distinct_nested"`.
   - `initial_k` has length `k`; `initial_k1` has length `k + 1`.
   - For `"colocated"`, all entries in both `initial_k` and `initial_k1` must be the same origin vertex $o$.
   - For `"distinct_nested"`, `initial_k` must have $k$ distinct vertices and `initial_k1` must equal `initial_k` with one additional distinct vertex appended.
4. **Exact Rational Formatting (NO FLOATING-POINT):**
   - Every rational string in `metrics` and `trace` MUST be formatted as a reduced `"num/den"` string **including `"/1"` for integers** (e.g., `"20/1"`, never `"20"`).
   - `metrics.ratio` must be `"inf"` if `cost_k == 0` and `cost_k1 > 0`.
   - `report` deterministically replays `(algorithm, metric, init_mode, initial_k, initial_k1, sequence)` and **fails with an error** if replayed `cost_k` or `cost_k1` differs from `witness.metrics.cost_k` / `witness.metrics.cost_k1`.
5. **Anomaly Requirement (`PLAN.md §6.5`):**
   - Every sample witness MUST satisfy the strict anomaly condition $\text{cost}_{k+1}(\sigma) > \text{cost}_k(\sigma)$ ($\Delta > 0$, $\rho > 1$) under exact-arithmetic replay.
   - If an input fails this condition ($\Delta \le 0$), `report` will still generate its SVG and summary entry for diagnostic inspection, **but will flag it as `NON-ANOMALY`** (via CLI warning, a `NON-ANOMALY` banner badge in the SVG, and `NON-ANOMALY` marking / Discovery Matrix exclusion in `summary.md`). Fix any non-anomalous witness before finalizing.
6. **`tie_break_tag`**: `"strict"`, `"tie_dependent"`, or `"unchecked"`.
7. **`cycle_detected`**: `true` if a positive-$\Delta$ repeating joint state cycle occurs, `false` otherwise.
8. **Do not modify the core simulator source code** (`src/algo/`, `src/metric/`, `src/search/`, `src/generalize.rs`, `src/report/`). If you write a temporary helper script (e.g., Python with `fractions.Fraction`) to compute exact distance matrices, `metrics`, and `trace` arrays before writing `witnesses_llm/*.json`, delete temporary scratch scripts or keep them outside `src/`.

## 4. Verification & SVG Generation Step

After writing all JSON witnesses to `witnesses_llm/`, run the repository's `report` subcommand to verify every witness against exact replay and generate `reports_llm/summary.md` and `reports_llm/trajectories/*.svg`:

- Using the container image (preferred, per `README.md`):
  ```bash
  mkdir -p witnesses_llm reports_llm
  podman run --rm \
    -v "$(pwd)/witnesses_llm:/app/witnesses_llm:ro" \
    -v "$(pwd)/reports_llm:/app/reports_llm" \
    k-server-anomalies cargo run --release -- report \
      --witness-dir witnesses_llm \
      --report-dir reports_llm
  ```
  *(Substitute `docker` for `podman` if Docker is used, or run `cargo run --release -- report --witness-dir witnesses_llm --report-dir reports_llm` directly if Rust `1.100.1` is available locally.)*

Fix any schema, metric-axiom, or replay-cost mismatches until `report` exits with status `0` and produces an SVG in `reports_llm/trajectories/<id>.svg` for every JSON file in `witnesses_llm/`.

## 5. Required Deliverables

1. **`witnesses_llm/*.json`** — One verified canonical `Witness` JSON file per constructed input family (plus any illuminating multi-$k$ or strict-vs-tie-dependent variants).
2. **`reports_llm/trajectories/*.svg` & `reports_llm/summary.md`** — Generated directly by `cargo run --release -- report --witness-dir witnesses_llm --report-dir reports_llm`.
3. **`reports_llm/ANOMALY_FAMILIES.md`** — Comprehensive analysis document containing:
   - **Master Summary Table:** Family name, `(algorithm, metric_family)`, `init_mode`, `tie_break_tag`, growth class (`unbounded_cycle` / `unbounded_horizon` / `bounded_length_weight_scaling`), asymptotic $\rho$ & $\Delta$ scaling, sample $|\sigma|$, exact sample $\rho$ & $\Delta$, and links to both `../witnesses_llm/<id>.json` and `trajectories/<id>.svg`.
   - **Per-Family Sections:** Formal parameterized construction rules, mathematical rationale / anomaly mechanism, asymptotic cost analysis, and concrete sample parameters + verified SVG link.
   - **Anomaly-Free Baselines & Non-Anomalous Pairs:** Brief explanation of why `lru` (uniform) and any non-anomalous pairs (e.g., `greedy` / `harmonic` on `uniform`) resist these constructions.

## 6. Final Verification Checklist

Before finishing, verify:
- [ ] Every anomalous `(algorithm, metric_family)` pair present in `witnesses_generalized/` is covered by at least one generalized input family.
- [ ] Every `(algorithm, metric_family)` pair for which Phase B only emitted a `bounded_length_weight_scaling` witness was explicitly checked for an `unbounded_cycle` construction—either adding a verified cyclic family + long sample witness or documenting why no repeating positive-$\Delta$ cycle exists.
- [ ] Every family where $\Delta(\sigma)$ grows with $|\sigma|$ has a concrete sample with a sufficiently long input clearly demonstrating sustained $\Delta(t)$ growth in its SVG.
- [ ] Every `witnesses_llm/*.json` passes `report` exact replay with zero errors and has a corresponding `reports_llm/trajectories/<id>.svg`.
- [ ] Zero `NON-ANOMALY` warnings are emitted by `report` (every sample witness strictly satisfies $\text{cost}_{k+1} > \text{cost}_k$).
- [ ] `reports_llm/ANOMALY_FAMILIES.md` clearly states the rationale, parameterized construction rules, and sample links for every family.
- [ ] Core simulator source files under `src/` remain unmodified.
````
