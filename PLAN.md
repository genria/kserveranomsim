# Specification & Implementation Plan: Belady-Like Anomalies in the $k$-Server Problem

---

## 1. Objective & Phased Scope

This project investigates **Belady-like anomalies** in online algorithms for the $k$-server problem—situations where giving an algorithm $k + 1$ servers instead of $k$ servers strictly *increases* its total movement cost on the same request sequence.

- **Phase A (Exploration & Discovery):** Build a high-performance, exact-arithmetic simulation and search engine in **Rust 1.100.1 (Edition 2024)** running inside an **Ubuntu 26.04** container to discover Belady-like anomalies across core $k$-server algorithms and metric spaces, verify and minimize counterexamples, and emit structured JSON witnesses, Markdown reports, and step-by-step metric-embedded SVG/ASCII algorithm-trace visualizations (`witnesses/` and `reports/`).
- **Phase B (Deterministic Generalization & Cost Maximization):** Using the witnesses from Phase A, run a witness-agnostic, deterministic generalizer (`generalize`) that runs two independent tracks **per `(algorithm, metric_family)` pair**: (1) ratio maximization ($\rho$, while keeping all alternative cost metrics computable) and (2) positive-$\Delta$ cycle discovery / greedy horizon extension (grouped per `(algorithm, metric_family)` so a cycle in one metric family never shadows cycle discovery in another), rendering generalized witnesses and SVGs (`witnesses_generalized/` and `reports_generalized/`).
- **Post-Phase-B Semantic Analysis (LLM Input-Family Synthesis):** Pass `witnesses_generalized/` and `reports_generalized/` to an agentic LLM using [`prompts/phase_b_llm_analysis.md`](prompts/phase_b_llm_analysis.md) to abstract the discovered anomalies into parameterized **input families** (formal construction rules + mathematical rationale in `reports_llm/ANOMALY_FAMILIES.md`), explicitly check whether any `(algorithm, metric_family)` pair with only a bounded-length Phase B witness also admits an `unbounded_cycle` construction, instantiate concrete canonical `Witness` JSON files in `witnesses_llm/` (with sufficiently long inputs whenever added cost $\Delta$ grows with $|\sigma|$), and verify exact replay, anomaly status (§6.5), and SVG rendering via `report --witness-dir witnesses_llm --report-dir reports_llm`.
- **Interactive HTML Trace Explorer & GitHub Pages Publishing:** Extend the reporting pipeline with a zero-dependency static HTML site generator (`site` subcommand and optional `report --html`) covering all generated report suites (`reports/`, `reports_generalized/`, `reports_llm/`). Visitors can browse report suites, filter/sort witnesses via an interactive Discovery Matrix, step forward and backward through each anomaly trace with synchronized metric snapshots and cumulative cost curves, read LLM-authored mathematical rationales parsed from `reports_llm/ANOMALY_FAMILIES.md`, download raw witness JSONs, and publish the latest local run publicly via GitHub Pages from a tracked `docs/` directory (§6.6).

---

## 2. Formal Definitions & Locked Specifications

### 2.1 Problem Setup
- **Metric space:** $(M, d)$ with integer distances $d : M \times M \to \mathbb{Z}_{\ge 0}$ satisfying identity of indiscernibles ($d(u, v) = 0 \iff u = v$), symmetry ($d(u, v) = d(v, u)$), and the triangle inequality ($d(u, w) \le d(u, v) + d(v, w)$). *(Any finite rational-weighted metric can be scaled by the LCM of denominators to integers without altering cost ratios or tie-breaking.)*
- **Exact arithmetic:** All distances, virtual server coordinates, movement costs, and metrics use exact integer/rational arithmetic (`i64` / `Ratio<i64>`, with `BigRational` for Harmonic probability distributions). No floating-point arithmetic in v1.
- **Server configurations:** Servers have fixed indices $0, 1, \dots, k - 1$ (and $k$ for the extra server in the $(k + 1)$-server instance). Two initial-configuration regimes are tested for every `(algorithm, metric, k)` pair:
  1. **Co-located:** All $k$ servers start at origin $o \in M$, and all $k + 1$ servers start at the same origin $o$.
  2. **Distinct Nested:** $S_k^{(0)}$ consists of $k$ distinct points in $M$, and $S_{k+1}^{(0)} = S_k^{(0)} \cup \{p\}$ with $p \in M \setminus S_k^{(0)}$ (requires $|M| \ge k + 1$).
- **Server comparison:** Strictly $k$ vs. $k + 1$ in v1.
- **Laziness:** Only **lazy** algorithm variants are tested (if $r_t$ is already covered by a physical server, zero physical servers move and step cost is $0$; otherwise, exactly one physical server moves to $r_t$).
- **Deterministic tie-breaking:** All ties (equidistant servers, equal work-function values, equal cumulative costs, etc.) are broken deterministically by **lowest server index**.
  - During post-discovery analysis, witnesses are tagged as `strict` (survives integer-scaled perturbation) or `tie_dependent`, without discarding tie-dependent witnesses.

### 2.2 Anomaly Condition & Cost Metrics
Given algorithm $A$, metric $(M, d)$, initial configurations $(S_k^{(0)}, S_{k+1}^{(0)})$, and request sequence $\sigma = (r_1, \dots, r_n)$, an anomaly occurs when:

$$\text{cost}_A(S_{k+1}^{(0)}, \sigma) > \text{cost}_A(S_k^{(0)}, \sigma)$$

- **Primary ranking / maximization metric (default):** Multiplicative cost ratio
  $$\rho(\sigma) = \frac{\text{cost}_A(S_{k+1}^{(0)}, \sigma)}{\text{cost}_A(S_k^{(0)}, \sigma)} > 1 \quad (\text{with } \rho = \infty \text{ if } \text{cost}_k = 0 \text{ and } \text{cost}_{k+1} > 0)$$
- **Additional metrics computed and stored for every witness:**
  - Additive difference: $\Delta(\sigma) = \text{cost}_{k+1}(\sigma) - \text{cost}_k(\sigma)$
  - Per-request added cost: $\Delta(\sigma) / |\sigma|$
  - Diameter-normalized added cost: $\Delta(\sigma) / \text{diam}(M)$

*(Invariant check: Offline $\text{OPT}$ must never exhibit an anomaly under either Co-located or Distinct Nested initial configs.)*

---

## 3. Target Algorithms & Edge-Case Rules (v1)

### 3.1 Validation Baselines (Uniform Metric / Paging)
- **FIFO:** Must rediscover Belady's classic anomaly ($k = 3 \to 4$, $|M| = 5$, $|\sigma| = 12$, cost $9 \to 10$, $\rho = 10/9$).
- **LRU:** Must report *no* anomaly across all tested spaces.

### 3.2 $k$-Server Algorithms
| Algorithm | Laziness / State | Applicable Metrics | Exact Behavior & Tie-Breaking |
| :--- | :--- | :--- | :--- |
| **Greedy** | Lazy, memoryless | All metrics | Move server $i$ minimizing $d(s_i, r_t)$; tie-break by lowest $i$. |
| **Lazy Double Coverage (LDC)** | Lazy physical, stateful virtual positions | 1D Line, Trees | Maintain exact rational virtual positions $V$ along edges/line. Advance unblocked virtual servers toward $r_t$ at equal speed until one reaches $r_t$ (tie-break lowest $i$). If $r_t \notin S$, move *only* physical server $i$ to $r_t$, paying $d(S_i, r_t)$. |
| **Balance($\alpha$)** | Lazy, stateful (cumulative cost $c_i$) | All metrics | Parameterized by rational $\alpha$; move server $i$ minimizing $c_i + \alpha \cdot d(s_i, r_t)$. Test **Balance** ($\alpha = 1$) and **Balance2 / Slack** ($\alpha = 2$); tie-break by lowest $i$. |
| **Work Function Algorithm (WFA)** | Lazy, stateful (DP table $w_t$) | Small finite metrics | Maintain exact integer work function $w_t(X)$ over all $k$-multisets $X$. Move server $i$ minimizing $w_{t-1}(S - s_i + r_t) + d(s_i, r_t)$; tie-break by lowest $i$. |
| **Harmonic** | Lazy, randomized | All metrics | If $r_t \notin S$, move server $i$ with probability $\frac{1/d(s_i, r_t)}{\sum_j 1/d(s_j, r_t)}$. Evaluated strictly via exact `BigRational` expected-cost DP over configuration distributions on small instances (no float Monte Carlo in v1). |

### 3.3 Explicit Edge-Case Rules
- **Lazy DC co-location & physical coverage:**
  1. A virtual server $i$ at position $v_i$ is **blocked** from $r_t$ if another virtual server $j \neq i$ lies on the unique simple path from $v_i$ to $r_t$—either strictly between $v_i$ and $r_t$, or co-located ($v_j = v_i$) with $j < i$. Thus at most one virtual server per co-located cluster moves toward $r_t$ (matching standard 1D line DC).
  2. On every request $r_t$, update virtual positions $V$ first (no-op if $r_t \in V$), identifying the virtual server $i$ now at $r_t$ (tie-break lowest $i$).
  3. For physical servers $S$: if $r_t \in S$ already, incur cost $0$ and do not move any physical server; otherwise move physical server $i$ from $S_i$ to $r_t$, incurring $d(S_i, r_t)$.
- **FIFO & LRU initial configurations (Uniform Metric):**
  - *Co-located at $o$:* Slot $0$ starts at $o$; slots $1 \dots k-1$ start empty. On a miss, if an empty slot exists, fill the lowest-index empty slot (cost $1$, no eviction); once full, evict by FIFO (oldest inserted) or LRU (least recently requested), tie-breaking by lowest server index.
  - *Distinct Nested:* Cache starts full with $S_k^{(0)}$ in index order $0 \dots k-1$ (slot $0$ oldest, slot $k-1$ newest; in $S_{k+1}^{(0)}$, extra slot $k$ is newest).
- **WFA initialization:** $w_0(X) = \text{min-cost matching}(S^{(0)}, X)$ for every $k$-multiset $X$ of vertices in $M$.
- **Harmonic distribution representation:** Use a deterministic `BTreeMap<Config, BigRational>` mapping reachable configurations to exact probability mass, accumulating $\mathbb{E}[\text{step\_cost}_t]$ as a `BigRational`.

---

## 4. Target Metric Spaces (v1)

All metric spaces use exact `i64` distances and validate metric axioms upon construction:
1. **Uniform Metric ($K_n$):** $d(u, v) = 1$ for $u \neq v$.
2. **1D Line (Unit Grid & Integer-Weighted):** Sorted integer coordinates $0 = x_0 < x_1 < \dots < x_{m-1}$ with $d(u, v) = |x_u - x_v|$.
3. **Weighted Stars & Trees:** Explicit tree adjacency with positive integer edge weights; shortest-path distances and unique simple paths precomputed (required for Lazy DC unblocked-server checks).
4. **Small General Finite Metrics:** Arbitrary symmetric integer distance matrices closed under Floyd–Warshall shortest paths (including canonical topologies like $C_4$, $C_5$, and randomly generated weighted graphs).

---

## 5. Exploration Strategy & Initial Parameter Ranges

### Tier 1: Exact Exhaustive / BFS Search
- Enumerate request sequences $\sigma$ up to length $L$, skipping consecutive duplicate requests ($r_t = r_{t-1}$) and pruning symmetry-equivalent first moves where applicable.
- For memoryless algorithms (Greedy), deduplicate/dominance-prune by joint state $(S_k, S_{k+1})$ to find shortest witnesses rapidly.
- Parallelized across CPU cores using `rayon`.

**Initial Tier 1 Ranges:**
| Algorithm Group | $k$ (vs. $k+1$) | $|M|$ | Max Length $L$ |
| :--- | :--- | :--- | :--- |
| FIFO / LRU (validation) | $1, 2, 3$ | $3, 4, 5$ | $14$ |
| Greedy, Lazy DC | $1, 2, 3$ | $3, 4, 5, 6$ | $12$ |
| Balance($\alpha$) | $1, 2, 3$ | $3, 4, 5$ | $10$ |
| WFA | $1, 2$ | $3, 4, 5$ | $9$ |
| Harmonic (exact `BigRational` DP) | $1, 2$ | $3, 4$ | $6$ |

### Tier 2: Randomized & Heuristic Search (Weighted Metrics & Longer Sequences)
- **Random sampling:** Rapidly test random integer-weighted lines, trees, and general metrics with random sequences ($L \le 40$).
- **Simulated Annealing / Evolutionary Search:** Optimize $\rho(\sigma)$ jointly over request sequences (insert, delete, substitute, swap) and integer edge weights (re-closing via shortest paths to preserve triangle inequality).
- Applies to all algorithms (for WFA up to $|M| \le 6, k \le 3, L \le 25$; for Harmonic up to $L \le 10$ exact DP).

### Tier 3: Near-Miss Inspection
- For any `(algorithm, metric_family)` pair where Tiers 1 and 2 find no anomaly, retain the top-10 **near-miss** sequences maximizing $\rho(\sigma) \le 1$ so trajectories can be inspected for adversarial constructions.

### Post-Discovery Pipeline
For every discovered anomaly:
1. **Minimize:** Greedily drop requests and unused vertices while preserving $\rho > 1$.
2. **Tie-break tag:** Test scaled integer perturbations ($\times 100 \pm 1$ on edge weights, re-closed) to label the witness `strict` vs. `tie_dependent`.
3. **Cycle check:** Detect whether the joint algorithm state repeats with net positive $\Delta$ (identifying unbounded additive cost vs. bounded additive cost for Phase B).

---

## 6. Tech Stack, Architecture, CLI & Output Schema

### 6.1 Stack & Directory Layout
- **Language & Toolchain:** **Rust 1.100.1 (Edition 2024)**, pinned via `rust-toolchain.toml`.
- **Core Crates:** `num-rational`, `num-bigint`, `num-traits`, `rayon`, `rand`, `serde`, `serde_json`, `clap`.

```text
k-server-anomalies/
├── PLAN.md
├── prompts/
│   └── phase_b_llm_analysis.md # Post-Phase-B LLM prompt for input-family synthesis & SVG verification
├── Dockerfile                 # Ubuntu 26.04 + Rust 1.100.1 execution environment
├── rust-toolchain.toml        # Pins Rust 1.100.1
├── Cargo.toml                 # Edition 2024
├── src/
│   ├── lib.rs                 # Library root (#![forbid(unsafe_code)])
│   ├── main.rs                # CLI entry point (validate, explore, report, generalize, site)
│   ├── generalize.rs          # Deterministic Phase B ratio maximizer & cycle/horizon extender
│   ├── metric/
│   │   ├── mod.rs             # Metric trait, VertexId, Distance (i64), Rational (Ratio<i64>)
│   │   ├── uniform.rs         # Uniform K_n
│   │   ├── line.rs            # Discrete & integer-weighted 1D line
│   │   ├── tree.rs            # Weighted star & tree + exact path/edge geometry
│   │   └── general.rs         # General finite metric + Floyd-Warshall + perturbation
│   ├── algo/
│   │   ├── mod.rs             # KServerAlgo trait, deterministic step & trace types
│   │   ├── paging.rs          # FIFO, LRU (validation)
│   │   ├── opt.rs             # Offline OPT (DP for monotonicity invariant check)
│   │   ├── greedy.rs          # Greedy
│   │   ├── lazy_dc.rs         # Lazy Double Coverage (line & tree, exact rational virtual pos)
│   │   ├── balance.rs         # Balance(alpha) (alpha=1, alpha=2)
│   │   ├── wfa.rs             # Work Function Algorithm (exact DP)
│   │   └── harmonic.rs        # Harmonic (exact BigRational expected-cost DP)
│   ├── search/
│   │   ├── mod.rs             # SearchConfig, Witness, NearMiss types
│   │   ├── exact.rs           # Tier 1 BFS / iterative deepening
│   │   └── heuristic.rs       # Tier 2 random + simulated annealing / evolutionary
│   └── report/
│       ├── mod.rs             # Witness minimizer, perturbation tagger, cycle detector
│       ├── json.rs            # Reproducible JSON witness export
│       ├── markdown.rs        # Summary tables & ASCII step-by-step traces
│       ├── trace.rs           # Deterministic witness replay for visual traces
│       ├── svg.rs             # Step-by-step metric-embedded SVG algorithm-trace visualizations & reusable per-step snapshot primitives
│       ├── rationale.rs       # Parser for reports_llm/ANOMALY_FAMILIES.md & offline LaTeX-to-HTML/Unicode math formatter
│       └── html.rs            # Self-contained interactive HTML trace explorer & multi-suite static site generator
├── docs/                      # Tracked GitHub Pages static site built from the latest local run (`site` subcommand)
│   ├── .nojekyll              # Disables Jekyll processing on GitHub Pages
│   ├── index.html             # Multi-suite landing page
│   ├── assets/                # Shared viewer.css and viewer.js (zero external CDNs)
│   ├── phase_a/               # Phase A suite index, interactive trace HTMLs, raw witness JSONs
│   ├── phase_b/               # Phase B generalized suite index, interactive trace HTMLs, raw witness JSONs
│   └── llm/                   # LLM families suite index, families.html, interactive trace HTMLs (with rationales), raw JSONs
├── witnesses/                 # Phase A output JSON witnesses (bind-mounted, gitignored)
├── reports/
│   ├── summary.md             # Phase A exploration summary (bind-mounted, gitignored)
│   └── trajectories/          # Phase A SVG algorithm-trace diagrams (bind-mounted, gitignored)
├── witnesses_generalized/     # Phase B generalized JSON witnesses (bind-mounted, gitignored)
├── reports_generalized/       # Phase B summary & SVG traces (bind-mounted, gitignored)
├── witnesses_llm/             # Post-Phase-B LLM input-family sample JSON witnesses (bind-mounted, gitignored)
├── reports_llm/               # Post-Phase-B ANOMALY_FAMILIES.md, summary.md & verified SVG traces (gitignored)
└── tests/
    └── validation.rs          # Metric axioms, FIFO anomaly, LRU no-anomaly, OPT invariant, SVG & HTML tests
```

### 6.2 CLI & Container Contract
All runs execute inside the Ubuntu 26.04 container:
```bash
# Build image
podman build -t k-server-anomalies .

# Run checks (fmt, clippy, tests)
podman run --rm k-server-anomalies bash -c \
  "cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test"

# Run validation, exploration, and reporting with persisted outputs
podman run --rm \
  -v "$(pwd)/witnesses:/app/witnesses" \
  -v "$(pwd)/reports:/app/reports" \
  k-server-anomalies cargo run --release -- <subcommand>
```

**CLI Subcommands:**
- `validate` — Runs built-in verification suite (metric axioms, FIFO $k=3 \to 4$ anomaly, LRU no-anomaly, OPT invariant).
- `explore --algo <all|fifo|lru|greedy|lazy-dc|balance|balance2|wfa|harmonic> --metric <all|uniform|line|tree|general> --tier <all|1|2> --seed <u64>` — Runs exploration, post-processes witnesses, and writes JSON files to `witnesses/`.
- `report [--witness-dir <PATH>] [--report-dir <PATH>] [--html]` — Reads canonical JSON witnesses from `<witness-dir>` (default: `witnesses`), deterministically replays each witness per §6.4 to verify exact `cost_k` and `cost_k1`, and generates `<report-dir>/summary.md` (with ASCII traces) and step-by-step metric-embedded SVG algorithm traces in `<report-dir>/trajectories/<witness_id>.svg`. When `--html` is passed, also emits a self-contained single-suite interactive HTML explorer in `<report-dir>/html/` (auto-detecting `<report-dir>/ANOMALY_FAMILIES.md` if present). Also used in the Post-Phase-B LLM workflow (`--witness-dir witnesses_llm --report-dir reports_llm`) to verify LLM-synthesized input-family samples and render their SVGs.
- `generalize [--input-witness-dir <PATH>] [--seed <u64>] [--max-weight <i64>] [--cycle-reps <usize>] [--witness-dir <PATH>] [--report-dir <PATH>]` — Runs the deterministic Phase B generalizer on Phase A witnesses to maximize exact $\rho$, extract/extend positive-$\Delta$ cycles and horizons, and emit generalized witnesses and SVGs.
- `site [--output-dir <PATH>] [--phase-a-witnesses <PATH>] [--phase-b-witnesses <PATH>] [--llm-witnesses <PATH>] [--llm-families-md <PATH>]` — Aggregates all available local suites (defaulting to `witnesses`, `witnesses_generalized`, and `witnesses_llm` plus `reports_llm/ANOMALY_FAMILIES.md`) into a unified, 100% self-contained static HTML site in `<output-dir>` (default: `docs`) ready for local browsing and GitHub Pages publication (§6.6).

### 6.3 Canonical JSON Witness Schema
Every file in `witnesses/<algo>_<metric>_<id>.json` serializes exact rationals as `"num/den"` strings (or `"inf"` when `cost_k == 0`) alongside exact integers where applicable:
```json
{
  "id": "fifo_uniform_k3_001",
  "algorithm": "fifo",
  "metric": { "kind": "uniform", "n": 4, "distances": [[0,1,1,1], ...] },
  "k": 3,
  "init_mode": "colocated",
  "initial_k": [0, 0, 0],
  "initial_k1": [0, 0, 0, 0],
  "sequence": [1, 2, 3, 0, ...],
  "metrics": {
    "cost_k": "9/1",
    "cost_k1": "10/1",
    "ratio": "10/9",
    "additive_diff": "1/1",
    "per_request_diff": "1/12",
    "normalized_diff": "1/1"
  },
  "tie_break_tag": "strict",
  "cycle_detected": false,
  "seed": 42,
  "trace": [
    {
      "step": 1,
      "request": 1,
      "servers_k": [0, 1, 0],
      "step_cost_k": "1/1",
      "servers_k1": [0, 1, 0, 0],
      "step_cost_k1": "1/1"
    }
  ]
}
```

### 6.4 SVG Algorithm-Trace & Anomaly-Origin Visualization Specification

Each `reports/trajectories/<witness_id>.svg` must be a **step-by-step visual trace of the algorithm executing on the actual metric space**, rendering both the $k$-server and $(k + 1)$-server configurations side-by-side at every step $t = 0, 1, \dots, |\sigma|$ so a viewer can directly observe the metric distances, server placements, algorithm decisions, and the exact step(s) where the Belady-like anomaly originates.

*(Abstract step-vs-vertex-index line charts that omit metric topology, edge weights, server configurations on the metric, and algorithm state are explicitly out of spec.)*

#### 1. Deterministic Replay & Pure-Integer Geometry
- **Replay from canonical witness:** Rather than bloating the §6.3 JSON witness schema, `report` deterministically replays each `Witness` (`algorithm`, `metric`, `init_mode`, `initial_k`, `initial_k1`, `sequence`) to capture full per-step transitions, algorithm-specific internal state, and cycle state indices (verifying that replayed totals match `witness.metrics`).
- **Exact arithmetic layout:** All SVG coordinates and metric scaling use pure integer / rational arithmetic (`i64` / `Ratio<i64>`, with precomputed exact integer trigonometric tables for circular/radial vertex layouts)—zero floating-point arithmetic.

#### 2. Overall SVG Layout (Top to Bottom)
1. **Header Banner & Legend:**
   - Witness ID, algorithm (including $\alpha$ for Balance), metric family & $|M|$, $k \to k + 1$, `init_mode`, full request sequence $\sigma$ (with the anomaly-origin request emphasized), exact summary metrics (`cost_k`, `cost_k1`, $\rho$, $\Delta$, `tie_break_tag`, `cycle_detected`, `seed`), and for general metrics a compact exact distance matrix reference.
   - Visual legend for server indices $s_0 \dots s_{k-1}$, extra server $s_k$ (distinct color + dashed outline), virtual servers $v_i$ (Lazy DC), request target ring $r_t$, movement arrow, `HIT (+0)` badge, and `DIVERGE` / `PENALTY` / `ANOMALY ORIGIN` / `CYCLE` markers.
2. **Cumulative Cost Progression Strip:**
   - Compact dual-series progression plot of $\text{cum}_k(t)$ vs. $\text{cum}_{k+1}(t)$ over $t = 0 \dots |\sigma|$ with the anomaly region ($\Delta(t) > 0$) shaded and the first crossover step marked.
3. **Step-by-Step Metric Configuration Trace ($t = 0, 1, \dots, |\sigma|$):**
   - One horizontal row per step with four aligned columns:
     - **Step & Request Column:** Step label (`t = 0 Init` or `t = i`, `req = v_r`) and visual status badges (`DIVERGE`, `PENALTY`, `ANOMALY ORIGIN`, `CYCLE`).
     - **$k$-Server Metric Snapshot:** The metric space drawn with fixed vertex layout, request vertex $r_t$ highlighted, physical server tokens placed directly on their vertices, a directed movement arrow from the moved server's prior vertex $s_i^{(t-1)}$ to $r_t$ annotated with `s_i (+cost)` (or explicit `HIT (+0)` badge when already covered), and algorithm-specific state annotations.
     - **$(k+1)$-Server Metric Snapshot:** Side-by-side rendering on the exact same metric layout with the extra server $s_k$ visually distinguished, enabling immediate visual diffing of configurations and moves.
     - **Cost & Running $\Delta$ Column:** Exact step costs (`+c_k` vs. `+c_{k+1}`), step diff $\delta_t = c_{k+1} - c_k$, running cumulative totals (`cum_k` vs. `cum_{k+1}`), and running anomaly gap $\Delta(t) = \text{cum}_{k+1}(t) - \text{cum}_k(t)$.

#### 3. Metric-Space Rendering Rules (Consistent Across All Steps)
Vertex coordinates are computed once per witness so every step snapshot shares identical metric geometry:
- **1D Line (`line`):** Horizontal number line with vertices positioned proportionally to exact integer coordinates $0 = x_0 < \dots < x_{m-1}$ (with a minimum visual separation guard preserving left-to-right order so closely spaced vertices never overlap), labeled with `v_i (x=...)` and gap distances $x_{i+1} - x_i$.
- **Weighted Stars & Trees (`tree`):** Crossing-free 2D layout (radial hub-and-spokes for stars; horizontal weighted path for paths; layered top-down tree rooted at a canonical center for branching trees), drawing every tree edge with its exact integer weight label `w`.
- **General Finite Metric (`general`):** Regular circular/polygon vertex layout (exact integer coordinates) drawing essential non-redundant shortest-path edges prominently with exact integer distance labels $d(u, v)$ (and lighter transitive chords for small $|M| \le 5$), paired with the compact distance matrix in the header.
- **Uniform Metric ($K_n$, `uniform`):** Symmetrical circular layout of the $n$ vertices with a `d(u,v) = 1` indicator (avoiding misleading linear vertex ordering).

#### 4. Algorithm-Specific State & Decision Annotations
To make *why* each algorithm moved a particular server immediately visible:
- **Greedy:** Annotates the chosen server's distance $d(s_i, r_t)$ and flags `[tie -> lowest idx]` whenever multiple servers are equidistant to $r_t$.
- **FIFO & LRU:** Renders a compact cache-slot queue strip beneath the $K_n$ vertices ordered **oldest (evict next) $\to$ newest**, marking empty slots (`∅`) during colocated warm-up and explicitly labeling `[fill]` or `[evict s_i]` on misses.
- **Lazy Double Coverage (LDC):** Renders **both** physical servers (`s_i`, filled badges on vertices) and exact rational virtual servers (`v_i`, hollow diamonds placed at their exact rational coordinate on the 1D line or exact rational `offset / weight` position along tree edges, labeled with exact values), plus dashed virtual-motion indicators showing unblocked virtual servers advancing toward $r_t$ and which virtual server arrived first.
- **Balance($\alpha$):** Annotates each server's cumulative cost $c_i$ and shows the candidate decision scores $c_i + \alpha \cdot d(s_i, r_t)$ on misses (highlighting the argmin and any tie-break).
- **Work Function Algorithm (WFA):** Annotates candidate move scores $w_{t-1}(S - s_i + r_t) + d(s_i, r_t)$ for each server $i$ on misses (highlighting the argmin and any tie-break).
- **Harmonic (exact `BigRational` DP):** Instead of rendering only a single mode configuration, displays each vertex's exact marginal server presence / expected occupancy directly on the metric, lists the top reachable sorted configurations with their exact rational probabilities (e.g., `[0,2]: 29/40, [0,1]: 11/40`), and shows the exact rational expected step cost $\mathbb{E}[\text{step\_cost}_t]$.

#### 5. Anomaly-Origin & Cycle Highlighting Rules
- **Divergence (`DIVERGE`, amber):** Flags the earliest step where the $(k+1)$-server instance diverges in move/eviction choice or configuration containment ($S_k^{(t)} \not\subseteq S_{k+1}^{(t)}$, or for Harmonic where expected costs/transitions diverge).
- **Penalty Step (`+δ_t`, red):** Highlights every step where $\text{step\_cost}_{k+1} > \text{step\_cost}_k$ (and marks steps where $\text{step\_cost}_{k+1} < \text{step\_cost}_k$ in green for contrast).
- **Anomaly Origin (`ANOMALY ORIGIN`, bold red):** Explicitly highlights the first step where cumulative $\Delta(t) = \text{cum}_{k+1}(t) - \text{cum}_k(t) > 0$.
- **Cycle Bounds (`CYCLE`, purple):** When `cycle_detected == true`, marks in-sequence repeating positive-$\Delta$ cycle start/end steps (or notes `Positive-Δ cycle on block repeat` in the header/footer when the cycle closes across repeated passes of $\sigma$).

### 6.5 Post-Phase-B LLM Input Verification & Non-Anomaly Flagging
Because LLM-synthesized inputs in `witnesses_llm/` are constructed externally rather than discovered directly by the search engine, every LLM-provided witness must be verified against the §2.2 anomaly condition during deterministic replay (`report`):
- **Anomaly requirement:** Every valid anomaly witness must satisfy $\text{cost}_A(S_{k+1}^{(0)}, \sigma) > \text{cost}_A(S_k^{(0)}, \sigma)$ (equivalently $\Delta(\sigma) > 0$ and $\rho(\sigma) > 1$) under exact-arithmetic replay.
- **Permissive generation with explicit flagging:** If an LLM-provided input fails the anomaly condition ($\text{cost}_{k+1}(\sigma) \le \text{cost}_k(\sigma)$, i.e., $\Delta(\sigma) \le 0$), the pipeline may still generate its SVG trace and summary entry for diagnostic inspection, **but must explicitly flag it as a `NON-ANOMALY`** across all outputs:
  1. **CLI output:** Emit a clear warning identifying the witness ID and exact replayed costs (`cost_k` vs. `cost_k1`).
  2. **SVG Header Banner:** Display a prominent `NON-ANOMALY (cost_{k+1} <= cost_k)` badge/status marker so the diagram cannot be mistaken for a confirmed Belady-like anomaly.
  3. **Markdown Summary (`summary.md`) & Discovery Matrix:** Flag the row as `non_anomaly` and exclude non-anomalous inputs from the Discovery Matrix's confirmed anomaly counts / best-$\rho$ entries.

### 6.6 Interactive HTML Trace Explorer, LLM Rationale Integration & GitHub Pages Publishing

To make discovered anomalies significantly easier to inspect and understand than static, vertically stacked SVGs, the reporting layer generates a 100% self-contained static `.html` site that lets visitors navigate across report suites and interactively step through every trace.

#### 1. Multi-Page HTML Navigation Flow
1. **Landing Page (`docs/index.html`):**
   - Project overview, brief explanation of Belady-like anomalies in the $k$-server problem, and suite cards linking into each available report suite from the latest local run:
     - **Phase A — Exploration Sweep** (`phase_a/`, sourced from `witnesses/`)
     - **Phase B — Deterministic Generalization** (`phase_b/`, sourced from `witnesses_generalized/`)
     - **Post-Phase-B — LLM Input Families** (`llm/`, sourced from `witnesses_llm/` + `reports_llm/ANOMALY_FAMILIES.md`)
   - High-level stats per suite (confirmed anomaly count, covered `(algorithm, metric_family)` pairs, peak $\rho$, cycle count) and quick navigation links.
2. **Report Suite Browser (`docs/<suite>/index.html`):**
   - Breadcrumb navigation back to the landing page and top bar switcher across suites.
   - Interactive **Discovery Matrix** across `(algorithm, metric_family)` pairs (clicking a cell filters the witness table to that pair; confirmed anomalies only per §6.5).
   - Filterable & sortable witness table: filter by algorithm, metric family, `init_mode`, `tie_break_tag` (`strict` / `tie_dependent`), `cycle_detected`, and search by witness ID / family name; sort by $\rho$, $\Delta$, $|\sigma|$, or $k$.
   - For the LLM suite (`llm/`), surfaces family metadata (family name, growth class such as `unbounded_cycle` / `unbounded_horizon` / `bounded_length_weight_scaling`, asymptotic $\rho$ / $\Delta$) and links to the rendered family synthesis overview (`docs/llm/families.html`).
3. **Interactive Trace Viewer (`docs/<suite>/traces/<witness_id>.html`):**
   - **Header & Status Strip:** Witness ID, algorithm (with $\alpha$ for Balance), metric family & $|M|$, $k \to k + 1$, `init_mode`, exact final `cost_k`, `cost_k1`, $\rho$, $\Delta$, `tie_break_tag`, `cycle_detected`, `NON-ANOMALY` warning badge if applicable (§6.5), link to download/view the raw canonical witness JSON (`../witnesses/<witness_id>.json`), and previous/next trace navigation within the suite.
   - **Interactive Playback & Step Controls:**
     - Step Backward (`Prev` / `←`), Step Forward (`Next` / `→`), Jump to Initial State (`t = 0` / `Home`), Jump to Final State (`t = |\sigma|` / `End`), and Play / Pause (`Space`) auto-advance with adjustable playback speed (`0.5x`, `1x`, `2x`, `4x`).
     - **Milestone Quick-Jump Buttons:** One-click jumps to **First Divergence** (`DIVERGE`), **Anomaly Origin** (first step where $\Delta(t) > 0$), and **Cycle Start / End** (`CYCLE`), when present.
     - **Interactive Request Timeline & Scrubber:** Clickable request chips (`t=0`, `t=1: v_r`, ...) color-coded by step status (`DIVERGE`, `PENALTY`, `ADVANTAGE`, `ANOMALY ORIGIN`, `CYCLE`) plus a synchronized **Cumulative Cost Progression Chart** ($\text{cum}_k(t)$ vs. $\text{cum}_{k+1}(t)$) with a live current-step vertical cursor supporting click-to-jump to any step $t$.
   - **Side-by-Side Metric-Embedded Stage ($k$ vs. $k + 1$ at Step $t$):**
     - Reuses the exact pure-integer `MetricLayout` and SVG snapshot drawing primitives refactored out of `src/report/svg.rs` (§6.4) so both the $k$-server and $(k+1)$-server snapshots at step $t$ preserve 100% of the exact-arithmetic visual fidelity: exact vertex coordinates/weights, compact distance matrix reference for `general` metrics, server tokens, dashed extra server $s_k$, directed movement arrow `s_i (+cost)`, `HIT (+0)` badges, Lazy DC exact rational virtual diamonds & virtual motion, Balance($\alpha$) cumulative costs & candidate scores, WFA candidate scores, FIFO/LRU cache slot queues, and Harmonic exact marginal occupancy & probability distribution.
     - **Current-Step Decision & Cost Diff Panel:** Structured readout for step $t$ explaining the requested vertex $r_t$, exact move/decision comparison between $k$ and $k+1$ (including tie-break alerts and algorithm-specific scores), step costs (`+c_k`, `+c_{k+1}`, $\delta_t$), and running totals (`cum_k`, `cum_{k+1}`, $\Delta(t)$).
   - **LLM Rationale & Family Context Panel (LLM Suite Traces):**
     - Displayed prominently alongside/below the interactive trace stage for witnesses in `llm/`, showing the **Family Name**, **Growth Class**, **Parameterized Construction Rules** (metric space, initial configurations, request sequence), **Mathematical Rationale**, and **Exact / Asymptotic Cost Behavior**.
4. **LLM Families Synthesis Page (`docs/llm/families.html`):**
   - Clean, offline-rendered HTML version of `reports_llm/ANOMALY_FAMILIES.md` with formatted math, Executive Summary, Master Summary Table, and per-family cards linking directly into each family's interactive trace (`traces/<witness_id>.html`) and raw witness JSON (`witnesses/<witness_id>.json`).

#### 2. LLM Rationale Parsing & Zero-CDN Math Formatting (`src/report/rationale.rs`)
- **Zero schema changes:** Parses `reports_llm/ANOMALY_FAMILIES.md` automatically by matching each `#### Family ...` section's `witnesses_llm/<id>.json` / `trajectories/<id>.svg` reference (and cross-checking Master Summary Table rows) to attach structured rationale metadata to the matching `Witness.id`. Works immediately with existing `witnesses_llm/` and `reports_llm/ANOMALY_FAMILIES.md` files without altering §6.3 `Witness` JSON.
- **100% Self-Contained Offline Math Rendering:** Zero external CDNs, external fonts, or JS frameworks. Inline LaTeX formulas (`$...$`) in `ANOMALY_FAMILIES.md` are converted in Rust into clean semantic HTML/Unicode math (Greek symbols `\rho`, `\Delta`, `\alpha`, `\sigma`, `\pi`, `\gamma`, operators `\to`, `\le`, `\ge`, `\neq`, `\infty`, `\approx`, `\in`, `\notin`, `\subseteq`, `\times`, `\cdot`, `\frac{a}{b}`, `\text{...}`, superscripts `<sup>`, subscripts `<sub>`) so every page renders crisply offline (`file://`) and on GitHub Pages.

#### 3. Coexistence with Static SVGs & CLI Workflow
- **Static SVGs preserved locally:** `report` continues generating `summary.md` and full stacked static `<witness_id>.svg` diagrams unchanged by default. Passing `report --html` additionally generates a self-contained single-suite interactive HTML explorer in `<report-dir>/html/`.
- **Lean GitHub Pages bundle (`site`):** `cargo run --release -- site` aggregates all present local suites (`witnesses/`, `witnesses_generalized/`, `witnesses_llm/` + `reports_llm/ANOMALY_FAMILIES.md`) into `docs/`, bundling interactive HTML traces + downloadable raw `<witness_id>.json` files while intentionally omitting the large stacked static `.svg` files to keep git commits compact. Stale generated files under `docs/` are cleared on each `site` run so `docs/` always reflects the latest local run cleanly.

#### 4. GitHub Pages Publishing (Tracked `docs/` on `main`)
- `witnesses*/` and `reports*/` remain excluded in `.gitignore`, while `docs/` is tracked on `main` and includes `docs/.nojekyll`.
- Publishing workflow after any local run:
  1. Run `explore` / `report` / `generalize` (and Post-Phase-B LLM analysis as needed) locally via `podman`.
  2. Run `podman run --rm -v "$(pwd):/app/work" ... site` (or bind-mounting `witnesses*`, `reports_llm`, and `docs`) to regenerate `docs/` from the latest local outputs.
  3. Commit and push `docs/` to `main`.
  4. Configure GitHub repository Settings → Pages → Source: **Deploy from a branch** → Branch: `main`, Folder: `/docs`.

---

## 7. Code Quality, Environment & Engineering Standards

### 7.1 Containerized Execution (Ubuntu 26.04)
- **All builds, tests, lints, and exploration runs must execute inside an Ubuntu 26.04 (`ubuntu:26.04`) container.**
- The `Dockerfile` installs `rustup` and the pinned `1.100.1` toolchain (with `rustfmt` and `clippy`).
- Host directories `witnesses/` and `reports/` are bind-mounted so generated outputs persist cleanly on the host.

### 7.2 Readability, Modularity & Performance Balance
Code must be written so another developer can read, understand, and modify it easily **without sacrificing performance or correctness**:
- **Clean separation of concerns:** Keep mathematical algorithm definitions (`src/algo/`) decoupled from search orchestration (`src/search/`), metric geometry (`src/metric/`), and reporting (`src/report/`). Adding a new $k$-server algorithm or metric space should require implementing one clean trait in a single file.
- **Idiomatic, self-documenting Rust:** Use descriptive domain types (`VertexId`, `ServerId`, `Distance`, `Rational`), small cohesive functions, shallow control flow, and explicit error handling (`Result` over silent panics).
- **Documentation of invariants:** Every public trait, struct, and non-trivial helper must have `///` doc comments. Mathematical subtleties (Lazy DC unblocked-server rules, WFA DP transitions, tie-breaking rules, symmetry pruning) must include concise inline comments explaining *why* the logic holds.
- **Performance by design, not obfuscation:** Achieve speed through clean data structures (flat distance matrices, precomputed tree paths, compact state keys, zero-overhead iterators, `rayon` parallelism) rather than unreadable micro-hacks. Any performance-motivated complexity must be isolated behind a clean helper with a comment explaining the invariant.
- **Safety:** Enforce `#![forbid(unsafe_code)]` at the crate root.

### 7.3 Static Analysis, Reproducibility & Testing
- **Formatting & linting:** Every change must pass `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` inside the Ubuntu 26.04 container.
- **Reproducibility:** All randomized search routines require an explicit `--seed` (logged in every witness JSON and Markdown report), and exact arithmetic ensures bit-for-bit identical results across runs.
- **Verification suite:** Mandatory automated tests covering:
  1. Metric axiom validation (symmetry, zero diagonal, triangle inequality).
  2. Paging validation: FIFO rediscovers the $k = 3 \to 4$ Belady anomaly ($\rho = 10/9$); LRU finds zero anomalies.
  3. Offline $\text{OPT}$ monotonicity invariant (never exhibits an anomaly under Co-located or Distinct Nested initial configs).
  4. Algorithm-specific unit tests (Lazy DC rational midpoints on lines/trees, Balance($\alpha$) cumulative costs, WFA DP consistency, Harmonic hand-checked expected costs).
  5. SVG algorithm-trace rendering tests covering all metric families (`uniform`, `line`, `tree`, `general`) and algorithm state annotations (`fifo`, `greedy`, `lazy-dc`, `balance`, `wfa`, `harmonic`), verifying metric geometry/weights, side-by-side server configurations, algorithm state, and anomaly-origin markers.
  6. Interactive HTML & rationale tests verifying `ANOMALY_FAMILIES.md` parsing, offline LaTeX-to-HTML/Unicode conversion, per-step SVG snapshot parity, `NON-ANOMALY` flagging in HTML, and multi-suite static site structure (`index.html`, `.nojekyll`, `assets/`, suite pages, trace pages, and raw JSON copies with zero external CDN URLs).

---

## 8. Implementation Milestones

Execute in order, verifying `fmt`, `clippy`, and `test` inside the Ubuntu 26.04 container at each milestone:

1. **Milestone 1 — Environment & Metric Core:** Set up `Dockerfile` (`ubuntu:26.04`), `rust-toolchain.toml` (`1.100.1`), `Cargo.toml` (Edition 2024), `#![forbid(unsafe_code)]`, and `src/metric/` (Uniform, Line, Tree, General) with axiom unit tests.
2. **Milestone 2 — Validation Baselines & Exact Search:** Implement `KServerAlgo` trait, `FIFO`, `LRU`, offline `OPT`, and Tier 1 exact search (`src/search/exact.rs`). Verify FIFO rediscovers the $k = 3 \to 4$ anomaly ($\rho = 10/9$) and LRU / OPT report zero anomalies.
3. **Milestone 3 — Core $k$-Server Algorithms:** Implement `Greedy`, `LazyDC` (line & tree with exact rational virtual positions), `Balance(alpha)` ($\alpha = 1, 2$), `WFA`, and `Harmonic` (exact `BigRational` DP), each with hand-checked unit tests.
4. **Milestone 4 — Heuristic Search & Post-Discovery Pipeline:** Implement Tier 2 randomized + simulated annealing/evolutionary search (`src/search/heuristic.rs`), Tier 3 near-miss retention, witness minimizer, integer-scaled perturbation tagger, and cycle detector.
5. **Milestone 5 — Reporting, Visualization & Initial Sweep:** Implement JSON witness export, `reports/summary.md` with ASCII traces, step-by-step metric-embedded SVG algorithm-trace visualizations (§6.4) with server configurations, algorithm state, and anomaly-origin highlights, CLI subcommands, and run the initial exploration sweep across all v1 algorithms and metrics.
6. **Milestone 6 — Interactive HTML Trace Explorer & GitHub Pages Publishing:** Expose reusable pure-integer per-step SVG snapshot & cost-strip primitives from `src/report/svg.rs`, implement `src/report/rationale.rs` (`ANOMALY_FAMILIES.md` parser + zero-CDN LaTeX-to-HTML/Unicode formatter) and `src/report/html.rs` (multi-suite landing page, interactive Discovery Matrix / filterable suite browsers, step-by-step interactive trace viewer with milestone jumps, synchronized cost scrubber, decision diff panel, and LLM rationale panel), wire the `site` subcommand and `report --html` flag in `src/main.rs`, add automated tests, update `README.md` with GitHub Pages instructions, and generate `docs/` from the current local run (§6.6).
