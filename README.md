# k-Server Belady-Like Anomalies Simulator

An exact-arithmetic simulation and search engine (Rust `1.100.1`, Edition 2024, `#![forbid(unsafe_code)]`) for discovering, minimizing, and analyzing **Belady-like anomalies** in online algorithms for the $k$-server problem—cases where giving an algorithm $k + 1$ servers strictly increases its cost compared to $k$ servers on the same request sequence.

See [PLAN.md](PLAN.md) for formal definitions, edge-case rules, parameter ranges, and the canonical witness schema.

## Key Properties

- **Exact arithmetic only (no floating-point):** Distances use `i64`, Lazy DC virtual positions and Balance($\alpha$) scalars use `Ratio<i64>`, and Harmonic expected-cost DP uses `BigRational`.
- **Algorithms:** Validation baselines (`fifo`, `lru`) + offline `OPT` monotonicity check, and core $k$-server algorithms (`greedy`, `lazy-dc`, `balance`, `balance2`, `wfa`, `harmonic`).
- **Metric spaces:** Uniform ($K_n$), 1D Line (unit & integer-weighted), Weighted Stars & Trees (with exact continuous path geometry), and General Finite Metrics (closed via Floyd–Warshall).
- **Initial configurations:** Tests both **Co-located** and **Distinct Nested** regimes for $k$ vs. $k + 1$ servers.
- **Post-discovery pipeline:** Witness minimization (requests & unused vertices), integer-scaled perturbation tagging (`strict` vs. `tie_dependent`), positive-$\Delta$ cycle detection, JSON witness export, Markdown summary with ASCII traces and Tier 3 near-misses, step-by-step metric-embedded SVG algorithm traces, and a 100% self-contained interactive HTML trace explorer (with LLM rationale panels) published to GitHub Pages via `docs/`.

## Quick Start (Containerized — Ubuntu 26.04 + Rust 1.100.1)

All builds, checks, and sweeps run inside the provided `Dockerfile` using `podman` (compatible with `docker` as well; substitute `docker` for `podman` if using Docker).

### 1. Build the Image

```bash
podman build -t k-server-anomalies .
```

### 2. Run Static Checks & Test Suite

```bash
podman run --rm k-server-anomalies bash -c \
  "cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test"
```

### 3. Reproduce Validation, Phase A Sweep, Phase B Generalization & Phase C LLM Analysis

All code in this repository encodes only the problem space itself (algorithms, metric spaces, exact simulation, and generic search/optimization)—nothing about specific anomalies is assumed or hardcoded. The intended workflow is:
1. **Phase A (`explore` + `report`):** Automated exact/heuristic sweep across all algorithms and metrics $\to$ `./witnesses` and `./reports`.
2. **Phase B (`generalize`):** Deterministic, witness-agnostic ratio maximization and cycle/horizon discovery **per `(algorithm, metric_family)` pair** on Phase A outputs (so a cycle in one metric family never shadows another) $\to$ `./witnesses_generalized` and `./reports_generalized`.
3. **Phase C (Semantic Analysis & Agentic LLM Synthesis):** Run the prompt in [`prompts/phase_c_llm_analysis.md`](prompts/phase_c_llm_analysis.md) against `./witnesses_generalized/` and `./reports_generalized/` (`summary.md` + step-by-step SVG traces). The LLM constructs parameterized **input families** (formal metric/configuration/sequence rules + mathematical rationale) in `./reports_llm/ANOMALY_FAMILIES.md`, explicitly checks every bounded-length `(algorithm, metric_family)` pair for additional `unbounded_cycle` constructions, writes verified canonical sample witnesses (with sufficiently long inputs whenever added cost $\Delta$ grows with $|\sigma|$) to `./witnesses_llm/*.json`, and runs `report` to verify exact replay (flagging any witness with $\text{cost}_{k+1} \le \text{cost}_k$ as `NON-ANOMALY`) and render `./reports_llm/summary.md` and `./reports_llm/trajectories/*.svg`.

```bash
mkdir -p witnesses reports witnesses_generalized reports_generalized witnesses_llm reports_llm

# Built-in verification suite (metric axioms, FIFO Belady anomaly, LRU anomaly-free, OPT monotonicity)
podman run --rm k-server-anomalies cargo run --release -- validate

# Phase A: Full Tier 1 + Tier 2 exploration sweep (writes JSON witnesses + Tier 3 near-misses to ./witnesses)
podman run --rm \
  -v "$(pwd)/witnesses:/app/witnesses" \
  k-server-anomalies cargo run --release -- explore --algo all --metric all --tier all --seed 42

# Generate Phase A ./reports/summary.md (with ASCII traces) and ./reports/trajectories/*.svg
podman run --rm \
  -v "$(pwd)/witnesses:/app/witnesses:ro" \
  -v "$(pwd)/reports:/app/reports" \
  k-server-anomalies cargo run --release -- report

# Phase B (Deterministic): Algorithmically maximize ratios & extract/extend cycles from Phase A witnesses
podman run --rm \
  -v "$(pwd)/witnesses:/app/witnesses:ro" \
  -v "$(pwd)/witnesses_generalized:/app/witnesses_generalized" \
  -v "$(pwd)/reports_generalized:/app/reports_generalized" \
  k-server-anomalies cargo run --release -- generalize --seed 42 --max-weight 200 --cycle-reps 3

# Phase C (LLM Verification & SVG Rendering): After running prompts/phase_c_llm_analysis.md
# to populate ./witnesses_llm/*.json and ./reports_llm/ANOMALY_FAMILIES.md, verify exact replay
# and generate ./reports_llm/summary.md + ./reports_llm/trajectories/*.svg
podman run --rm \
  -v "$(pwd)/witnesses_llm:/app/witnesses_llm:ro" \
  -v "$(pwd)/reports_llm:/app/reports_llm" \
  k-server-anomalies cargo run --release -- report \
    --witness-dir witnesses_llm \
    --report-dir reports_llm

# Interactive HTML Site (GitHub Pages): Aggregate all available local suites (Phase A, Phase B,
# and Phase C LLM Families with rationales from reports_llm/ANOMALY_FAMILIES.md) into tracked ./docs/
mkdir -p docs
podman run --rm \
  -v "$(pwd)/witnesses:/app/witnesses:ro" \
  -v "$(pwd)/witnesses_generalized:/app/witnesses_generalized:ro" \
  -v "$(pwd)/witnesses_llm:/app/witnesses_llm:ro" \
  -v "$(pwd)/reports_llm:/app/reports_llm:ro" \
  -v "$(pwd)/docs:/app/docs" \
  k-server-anomalies cargo run --release -- site --output-dir docs
```

### 4. Publishing the Latest Local Run to GitHub Pages

The `site` subcommand builds a 100% self-contained, zero-CDN static site into `docs/` (including `docs/.nojekyll`, interactive step-by-step trace viewers, downloadable raw witness JSONs, and LLM mathematical rationales parsed from `reports_llm/ANOMALY_FAMILIES.md`):

1. Run the `site` command above after your latest local simulation/analysis run.
2. Open `docs/index.html` locally in a browser to preview (works directly over `file://`).
3. Commit and push `docs/` to `main`.
4. In your GitHub repository: **Settings → Pages → Source: Deploy from a branch → Branch: `main`, Folder: `/docs`**.

## CLI Reference

- `validate` — Runs metric axiom verification, FIFO $k = 3 \to 4$ anomaly rediscovery, LRU Tier 1 zero-anomaly verification, and offline `OPT` monotonicity checks.
- `explore [OPTIONS]`
  - `--algo <all|fifo|lru|greedy|lazy-dc|balance|balance2|wfa|harmonic>` (default: `all`)
  - `--metric <all|uniform|line|tree|general>` (default: `all`)
  - `--tier <all|1|2>` — `1` = exact BFS with dominance pruning, `2` = randomized + exact-rational simulated annealing (default: `all`)
  - `--seed <u64>` — deterministic RNG seed logged in every witness and report (default: `42`)
  - `--witness-dir <PATH>` (default: `witnesses`)
- `report [OPTIONS]`
  - `--witness-dir <PATH>` (default: `witnesses`)
  - `--report-dir <PATH>` (default: `reports`)
  - `--html` — also emit a self-contained single-suite interactive HTML explorer in `<report-dir>/html/`
- `generalize [OPTIONS]` — Deterministic Phase B engine (zero hardcoded templates): reads Phase A witnesses, maximizes exact $\rho$ via coordinate ascent / coupled multiplicative weight scaling and joint metric+sequence exact-rational SA (including subblock repetition), extracts/extends maximum-ratio cycles (or greedy $\Delta$-horizons) independently **per `(algorithm, metric_family)`** via BFS + `i128` Bellman–Ford + exact-rational binary search, and renders SVGs.
  - `--input-witness-dir <PATH>` (default: `witnesses`)
  - `--seed <u64>` (default: `42`), `--max-weight <i64>` (default: `200`), `--cycle-reps <usize>` (default: `3`)
  - `--witness-dir <PATH>` (default: `witnesses_generalized`), `--report-dir <PATH>` (default: `reports_generalized`)
- `site [OPTIONS]` — Generates a unified, zero-CDN multi-suite interactive HTML explorer in `--output-dir` (default: `docs`) ready for offline viewing and GitHub Pages publishing (`main /docs`).
  - `--output-dir <PATH>` (default: `docs`)
  - `--phase-a-witnesses <PATH>` (default: `witnesses`), `--phase-b-witnesses <PATH>` (default: `witnesses_generalized`), `--llm-witnesses <PATH>` (default: `witnesses_llm`)
  - `--llm-families-md <PATH>` (default: `reports_llm/ANOMALY_FAMILIES.md`)

## Repository Layout

```text
.
├── Dockerfile             # Ubuntu 26.04 + Rust 1.100.1 execution environment
├── rust-toolchain.toml    # Pinned Rust 1.100.1 toolchain
├── Cargo.toml             # Crate manifest (Edition 2024)
├── Cargo.lock             # Pinned dependency lockfile (reproducible `--locked` builds)
├── LICENSE                # MIT license
├── PLAN.md                # Full specification, edge-case rules, and witness schema
├── prompts/
│   └── phase_c_llm_analysis.md # Phase C LLM prompt for input-family synthesis & SVG verification
├── src/
│   ├── main.rs            # CLI entry point (validate, explore, report, generalize, site)
│   ├── lib.rs             # Library root (#![forbid(unsafe_code)])
│   ├── metric/            # Uniform, Line, Tree (exact TreePoint geometry), General
│   ├── algo/              # FIFO, LRU, OPT, Greedy, LazyDC, Balance(alpha), WFA, Harmonic
│   ├── search/            # Tier 1 exact BFS and Tier 2 randomized + SA search
│   ├── generalize.rs      # Deterministic Phase B ratio maximizer & cycle extractor
│   └── report/            # Minimization, perturbation tagging, cycle check, JSON, Markdown, SVG, Rationale, HTML
├── docs/                  # Tracked GitHub Pages static interactive trace explorer (generated by `site`)
└── tests/
    └── validation.rs      # Automated axiom, baseline, algorithm, SVG, rationale, and HTML tests
```

Generated raw simulation directories (`witnesses*/` and `reports*/`, including Phase A, Phase B, and Phase C LLM-synthesized outputs) are excluded from version control via `.gitignore` and can be regenerated deterministically with the commands above, while `docs/` stores the tracked static HTML snapshot published to GitHub Pages.

## License

MIT — see [LICENSE](LICENSE).
