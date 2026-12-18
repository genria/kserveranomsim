# k-Server Belady-Like Anomalies Simulator

An exact-arithmetic simulation and search engine (Rust `1.100.1`, Edition 2024, `#![forbid(unsafe_code)]`) for discovering, minimizing, and analyzing **Belady-like anomalies** in online algorithms for the $k$-server problem—cases where giving an algorithm $k + 1$ servers strictly increases its cost compared to $k$ servers on the same request sequence.

See [PLAN.md](PLAN.md) for formal definitions, edge-case rules, parameter ranges, and the canonical witness schema.

## Key Properties

- **Exact arithmetic only (no floating-point):** Distances use `i64`, Lazy DC virtual positions and Balance($\alpha$) scalars use `Ratio<i64>`, and Harmonic expected-cost DP uses `BigRational`.
- **Algorithms:** Validation baselines (`fifo`, `lru`) + offline `OPT` monotonicity check, and core $k$-server algorithms (`greedy`, `lazy-dc`, `balance`, `balance2`, `wfa`, `harmonic`).
- **Metric spaces:** Uniform ($K_n$), 1D Line (unit & integer-weighted), Weighted Stars & Trees (with exact continuous path geometry), and General Finite Metrics (closed via Floyd–Warshall).
- **Initial configurations:** Tests both **Co-located** and **Distinct Nested** regimes for $k$ vs. $k + 1$ servers.
- **Post-discovery pipeline:** Witness minimization (requests & unused vertices), integer-scaled perturbation tagging (`strict` vs. `tie_dependent`), positive-$\Delta$ cycle detection, JSON witness export, Markdown summary with ASCII traces and Tier 3 near-misses, and SVG trajectory plots.

## Quick Start (Containerized — Ubuntu 26.04 + Rust 1.100.1)

All builds, checks, and sweeps run inside the provided `Dockerfile` (compatible with both `docker` and `podman`; substitute `podman` for `docker` if using Podman).

### 1. Build the Image

```bash
docker build -t k-server-anomalies .
```

### 2. Run Static Checks & Test Suite

```bash
docker run --rm k-server-anomalies bash -c \
  "cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test"
```

### 3. Reproduce Validation, Full Sweep & Reports 

```bash
mkdir -p witnesses reports

# Built-in verification suite (metric axioms, FIFO Belady anomaly, LRU anomaly-free, OPT monotonicity)
docker run --rm k-server-anomalies cargo run --release -- validate

# Full Tier 1 + Tier 2 exploration sweep (writes JSON witnesses + Tier 3 near-misses to ./witnesses)
docker run --rm \
  -v "$(pwd)/witnesses:/app/witnesses" \
  -v "$(pwd)/reports:/app/reports" \
  k-server-anomalies cargo run --release -- explore --algo all --metric all --tier all --seed 42

# Generate ./reports/summary.md (with ASCII traces) and ./reports/trajectories/*.svg
docker run --rm \
  -v "$(pwd)/witnesses:/app/witnesses" \
  -v "$(pwd)/reports:/app/reports" \
  k-server-anomalies cargo run --release -- report
```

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

## Repository Layout

```text
.
├── Dockerfile             # Ubuntu 26.04 + Rust 1.100.1 execution environment
├── rust-toolchain.toml    # Pinned Rust 1.100.1 toolchain
├── Cargo.toml             # Crate manifest (Edition 2024)
├── PLAN.md                # Full specification, edge-case rules, and witness schema
├── src/
│   ├── main.rs            # CLI entry point (validate, explore, report)
│   ├── lib.rs             # Library root (#![forbid(unsafe_code)])
│   ├── metric/            # Uniform, Line, Tree (exact TreePoint geometry), General
│   ├── algo/              # FIFO, LRU, OPT, Greedy, LazyDC, Balance(alpha), WFA, Harmonic
│   ├── search/            # Tier 1 exact BFS and Tier 2 randomized + SA search
│   └── report/            # Minimization, perturbation tagging, cycle check, JSON, Markdown, SVG
└── tests/
    └── validation.rs      # Automated axiom, baseline, algorithm, and pipeline tests
```

Generated directories (`witnesses/` and `reports/`) are excluded from version control via `.gitignore` and can be regenerated deterministically with the commands above.
