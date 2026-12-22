//! CLI entry point for the $k$-server Belady-like anomaly simulator.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use num_bigint::BigInt;
use num_rational::BigRational;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

use k_server_anomalies::algo::{
    AlgorithmKind, InitMode, InitialConfigPair, check_opt_monotonicity, evaluate_sequence,
};
use k_server_anomalies::generalize::{PhaseBConfig, run_phase_b_generalizer};
use k_server_anomalies::metric::{
    Distance, GeneralMetric, LineMetric, Metric, MetricSpace, TreeMetric, UniformMetric,
};
use k_server_anomalies::report::html::{
    SuiteSpec, generate_multi_suite_site, generate_single_suite_site,
};
use k_server_anomalies::report::json::{
    NearMissRecord, load_near_misses, load_witnesses, write_near_misses, write_witness,
};
use k_server_anomalies::report::markdown::render_summary_markdown;
use k_server_anomalies::report::rationale::AnomalyFamiliesIndex;
use k_server_anomalies::report::svg::render_trajectory_svg_verified;
use k_server_anomalies::report::{finalize_witness, format_eval_brief};
use k_server_anomalies::search::exact::{ExactSearchConfig, exact_bfs_search, insert_near_miss};
use k_server_anomalies::search::heuristic::{
    HeuristicSearchConfig, MetricFamily, heuristic_search,
};
use k_server_anomalies::search::{NearMiss, SearchHit};

#[derive(Debug, Parser)]
#[command(
    name = "k-server-anomalies",
    about = "Exact-arithmetic discovery and analysis of Belady-like anomalies in the k-server problem"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Run built-in verification suite (metric axioms, FIFO anomaly, LRU no-anomaly, OPT invariant).
    Validate,

    /// Run Tier 1 exact and/or Tier 2 heuristic exploration, post-process witnesses, and write JSON outputs.
    Explore {
        /// Target algorithm selector.
        #[arg(long, value_enum, default_value_t = AlgoArg::All)]
        algo: AlgoArg,

        /// Target metric family selector.
        #[arg(long, value_enum, default_value_t = MetricArg::All)]
        metric: MetricArg,

        /// Exploration tier selector (1 = exact BFS, 2 = randomized + SA, all = both).
        #[arg(long, value_enum, default_value_t = TierArg::All)]
        tier: TierArg,

        /// Deterministic RNG seed for Tier 2 and perturbation tagging.
        #[arg(long, default_value_t = 42)]
        seed: u64,

        /// Directory for output JSON witness files.
        #[arg(long, default_value = "witnesses")]
        witness_dir: PathBuf,
    },

    /// Read JSON witnesses and generate Markdown summary + SVG trajectory visualizations
    /// (and optionally a self-contained single-suite interactive HTML explorer).
    Report {
        /// Directory containing JSON witness files.
        #[arg(long, default_value = "witnesses")]
        witness_dir: PathBuf,

        /// Directory for output Markdown summary and SVG trajectory plots.
        #[arg(long, default_value = "reports")]
        report_dir: PathBuf,

        /// Also emit a self-contained single-suite interactive HTML explorer in `<report-dir>/html`.
        #[arg(long, default_value_t = false)]
        html: bool,
    },

    /// Run the algorithmic Phase B generalizer on Phase A witnesses to maximize cost ratios,
    /// discover and extend positive-delta cycles / horizons, and render SVG trajectories.
    Generalize {
        /// Input directory containing Phase A JSON witness files.
        #[arg(long, default_value = "witnesses")]
        input_witness_dir: PathBuf,

        /// Deterministic RNG seed for optimization and tie-break perturbation tagging.
        #[arg(long, default_value_t = 42)]
        seed: u64,

        /// Maximum integer edge weight / gap allowed during ratio maximization.
        #[arg(long, default_value_t = 200)]
        max_weight: Distance,

        /// Target number of cycle repetitions when extending discovered cycles.
        #[arg(long, default_value_t = 3)]
        cycle_reps: usize,

        /// Output directory for Phase B generalized JSON witness files.
        #[arg(long, default_value = "witnesses_generalized")]
        witness_dir: PathBuf,

        /// Output directory for Phase B Markdown summary and SVG trajectory plots.
        #[arg(long, default_value = "reports_generalized")]
        report_dir: PathBuf,
    },

    /// Build a self-contained, zero-CDN multi-suite interactive HTML site from local witness
    /// directories (and LLM rationales) ready for local viewing and GitHub Pages publishing.
    Site {
        /// Output directory for the generated static HTML site (default: `docs` for GitHub Pages).
        #[arg(long, default_value = "docs")]
        output_dir: PathBuf,

        /// Phase A exploration JSON witness directory.
        #[arg(long, default_value = "witnesses")]
        phase_a_witnesses: PathBuf,

        /// Phase B deterministic generalized JSON witness directory.
        #[arg(long, default_value = "witnesses_generalized")]
        phase_b_witnesses: PathBuf,

        /// Post-Phase-B LLM input-family JSON witness directory.
        #[arg(long, default_value = "witnesses_llm")]
        llm_witnesses: PathBuf,

        /// Path to `ANOMALY_FAMILIES.md` containing mathematical rationales for LLM witnesses.
        #[arg(long, default_value = "reports_llm/ANOMALY_FAMILIES.md")]
        llm_families_md: PathBuf,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum AlgoArg {
    All,
    Fifo,
    Lru,
    Greedy,
    LazyDc,
    Balance,
    Balance2,
    Wfa,
    Harmonic,
}

impl AlgoArg {
    fn resolve(self) -> Vec<AlgorithmKind> {
        match self {
            Self::All => AlgorithmKind::all().to_vec(),
            Self::Fifo => vec![AlgorithmKind::Fifo],
            Self::Lru => vec![AlgorithmKind::Lru],
            Self::Greedy => vec![AlgorithmKind::Greedy],
            Self::LazyDc => vec![AlgorithmKind::LazyDc],
            Self::Balance => vec![AlgorithmKind::Balance],
            Self::Balance2 => vec![AlgorithmKind::Balance2],
            Self::Wfa => vec![AlgorithmKind::Wfa],
            Self::Harmonic => vec![AlgorithmKind::Harmonic],
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum MetricArg {
    All,
    Uniform,
    Line,
    Tree,
    General,
}

impl MetricArg {
    fn resolve(self) -> Vec<MetricFamily> {
        match self {
            Self::All => MetricFamily::all().to_vec(),
            Self::Uniform => vec![MetricFamily::Uniform],
            Self::Line => vec![MetricFamily::Line],
            Self::Tree => vec![MetricFamily::Tree],
            Self::General => vec![MetricFamily::General],
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum TierArg {
    All,
    #[value(name = "1")]
    Tier1,
    #[value(name = "2")]
    Tier2,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Commands::Validate => run_validate(),
        Commands::Explore {
            algo,
            metric,
            tier,
            seed,
            witness_dir,
        } => run_explore(algo, metric, tier, seed, &witness_dir),
        Commands::Report {
            witness_dir,
            report_dir,
            html,
        } => run_report(&witness_dir, &report_dir, html),
        Commands::Generalize {
            input_witness_dir,
            seed,
            max_weight,
            cycle_reps,
            witness_dir,
            report_dir,
        } => run_generalize(
            &input_witness_dir,
            seed,
            max_weight,
            cycle_reps,
            &witness_dir,
            &report_dir,
        ),
        Commands::Site {
            output_dir,
            phase_a_witnesses,
            phase_b_witnesses,
            llm_witnesses,
            llm_families_md,
        } => run_site(
            &output_dir,
            &phase_a_witnesses,
            &phase_b_witnesses,
            &llm_witnesses,
            &llm_families_md,
        ),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run_validate() -> Result<(), String> {
    println!("=== k-server-anomalies Validation Suite ===");

    // 1. Metric axioms
    let spaces = vec![
        MetricSpace::Uniform(UniformMetric::new(5).map_err(|e| e.to_string())?),
        MetricSpace::Line(LineMetric::new(vec![0, 2, 5, 11]).map_err(|e| e.to_string())?),
        MetricSpace::Tree(TreeMetric::star(&[2, 5, 7]).map_err(|e| e.to_string())?),
        MetricSpace::General(GeneralMetric::cycle(5).map_err(|e| e.to_string())?),
    ];
    for s in &spaces {
        s.validate().map_err(|e| e.to_string())?;
    }
    println!("[PASS] Metric axioms verified across Uniform, Line, Tree, and General spaces");

    // 2. FIFO Belady anomaly (classic 9 -> 10, rho = 10/9 + exact BFS rediscovery)
    let u5 = MetricSpace::Uniform(UniformMetric::new(5).map_err(|e| e.to_string())?);
    let fifo_init = InitialConfigPair::colocated(3, 0);
    let classic_seq = vec![1, 2, 3, 4, 1, 2, 0, 1, 2, 3, 4, 0];
    let (eval, _) = evaluate_sequence(AlgorithmKind::Fifo, &u5, &fifo_init, &classic_seq, false)?;
    if eval.cost_k != BigRational::from_integer(BigInt::from(9))
        || eval.cost_k1 != BigRational::from_integer(BigInt::from(10))
    {
        return Err(format!(
            "FIFO classic Belady sequence failed: got {}",
            format_eval_brief(&eval)
        ));
    }
    let bfs_cfg = ExactSearchConfig {
        max_len: 14,
        stop_at_first_anomaly_len: true,
        ..Default::default()
    };
    let fifo_out = exact_bfs_search(AlgorithmKind::Fifo, &u5, &fifo_init, &bfs_cfg)?;
    let fifo_hit = fifo_out
        .best_anomaly
        .ok_or_else(|| "Tier 1 exact BFS failed to discover FIFO anomaly".to_string())?;
    println!(
        "[PASS] FIFO Belady anomaly verified (classic 9/1 -> 10/1 rho=10/9; BFS found {} at len={})",
        format_eval_brief(&fifo_hit.eval),
        fifo_hit.sequence.len()
    );

    // 3. LRU no-anomaly check across Tier 1 ranges
    for n in [3, 4, 5] {
        let u = MetricSpace::Uniform(UniformMetric::new(n).map_err(|e| e.to_string())?);
        for k in [1, 2, 3] {
            if k + 1 > n {
                continue;
            }
            for init in [
                InitialConfigPair::colocated(k, 0),
                InitialConfigPair::distinct_nested((0..k).collect(), k),
            ] {
                let out = exact_bfs_search(AlgorithmKind::Lru, &u, &init, &bfs_cfg)?;
                if let Some(bad) = out.best_anomaly {
                    return Err(format!(
                        "LRU unexpectedly reported an anomaly on n={n}, k={k}, mode={}: {:?}",
                        init.mode, bad.sequence
                    ));
                }
            }
        }
    }
    println!(
        "[PASS] LRU verified anomaly-free across all Tier 1 uniform instances (n=3..5, k=1..3, L<=14)"
    );

    // 4. Offline OPT monotonicity invariant
    let mut rng = StdRng::seed_from_u64(42);
    let opt_spaces = vec![
        MetricSpace::Uniform(UniformMetric::new(5).map_err(|e| e.to_string())?),
        MetricSpace::Line(LineMetric::new(vec![0, 1, 4, 9, 15]).map_err(|e| e.to_string())?),
        MetricSpace::Tree(TreeMetric::star(&[2, 5, 3, 7]).map_err(|e| e.to_string())?),
        MetricSpace::General(
            GeneralMetric::weighted_cycle(&[1, 3, 2, 5, 4]).map_err(|e| e.to_string())?,
        ),
    ];
    let mut opt_checks = 0usize;
    for space in &opt_spaces {
        let n = space.num_vertices();
        for k in [1, 2, 3] {
            for init in [
                InitialConfigPair::colocated(k, 0),
                InitialConfigPair::distinct_nested((0..k).collect(), k),
            ] {
                for _ in 0..20 {
                    let len = rng.gen_range(4..=12);
                    let seq: Vec<usize> = (0..len).map(|_| rng.gen_range(0..n)).collect();
                    check_opt_monotonicity(space, &init, &seq).map_err(|(ok, ok1)| {
                        format!(
                            "OPT monotonicity violated on {} (k={}, mode={}): {ok} -> {ok1}",
                            space.label(),
                            k,
                            init.mode
                        )
                    })?;
                    opt_checks += 1;
                }
            }
        }
    }
    println!(
        "[PASS] Offline OPT monotonicity invariant verified across {opt_checks} instances (Co-located & Distinct Nested)"
    );
    Ok(())
}

/// Canonical Tier 1 metric instances for a given `(family, n)`.
fn tier1_metrics(family: MetricFamily, n: usize) -> Vec<MetricSpace> {
    match family {
        MetricFamily::Uniform => vec![MetricSpace::Uniform(UniformMetric::new(n).unwrap())],
        MetricFamily::Line => {
            let mut out = vec![MetricSpace::Line(LineMetric::unit_grid(n).unwrap())];
            // Asymmetric integer-weighted lines that expose distance-ratio anomalies.
            let asym_gaps: Vec<Distance> = [1, 3, 2, 5, 4, 7].into_iter().take(n - 1).collect();
            out.push(MetricSpace::Line(
                LineMetric::from_gaps(&asym_gaps).unwrap(),
            ));
            let exp_gaps: Vec<Distance> = [1, 2, 4, 8, 16].into_iter().take(n - 1).collect();
            out.push(MetricSpace::Line(LineMetric::from_gaps(&exp_gaps).unwrap()));
            out
        }
        MetricFamily::Tree => {
            let mut out = vec![MetricSpace::Tree(
                TreeMetric::star(&vec![1; n - 1]).unwrap(),
            )];
            let star_w: Vec<Distance> = [1, 2, 4, 7, 3].into_iter().take(n - 1).collect();
            out.push(MetricSpace::Tree(TreeMetric::star(&star_w).unwrap()));
            if n >= 4 {
                // Weighted broom / double-star tree with internal branching.
                let mut edges = vec![(0, 1, 2), (1, 2, 3), (1, 3, 1)];
                for v in 4..n {
                    edges.push((0, v, (v as Distance) + 1));
                }
                out.push(MetricSpace::Tree(TreeMetric::new(n, edges).unwrap()));
            }
            out
        }
        MetricFamily::General => {
            let mut out = Vec::new();
            if n >= 3 {
                out.push(MetricSpace::General(GeneralMetric::cycle(n).unwrap()));
                let cyc_w: Vec<Distance> = [1, 3, 2, 5, 4, 6].into_iter().take(n).collect();
                out.push(MetricSpace::General(
                    GeneralMetric::weighted_cycle(&cyc_w).unwrap(),
                ));
            }
            out
        }
    }
}

/// Canonical Tier 1 initial config pairs for `(family, n, k)` covering both Co-located
/// and Distinct Nested regimes.
fn tier1_init_pairs(family: MetricFamily, n: usize, k: usize) -> Vec<InitialConfigPair> {
    let mut pairs = Vec::new();
    // Co-located at vertex 0
    pairs.push(InitialConfigPair::colocated(k, 0));
    if family != MetricFamily::Uniform && n >= 3 {
        // Also test a non-endpoint origin on asymmetric spaces.
        pairs.push(InitialConfigPair::colocated(k, n / 2));
    }
    // Distinct Nested
    if n > k {
        pairs.push(InitialConfigPair::distinct_nested((0..k).collect(), k));
        if family != MetricFamily::Uniform && n >= k + 2 {
            // Spaced distinct nested placement (e.g. endpoints + interior extra server).
            let mut base = Vec::with_capacity(k);
            base.push(0);
            for i in 1..k {
                let v = (i * (n - 1)) / k.max(1);
                if !base.contains(&v) {
                    base.push(v);
                }
            }
            for v in 0..n {
                if base.len() == k {
                    break;
                }
                if !base.contains(&v) {
                    base.push(v);
                }
            }
            if let Some(extra) = (0..n).rev().find(|v| !base.contains(v)) {
                let alt = InitialConfigPair::distinct_nested(base, extra);
                if !pairs.contains(&alt) {
                    pairs.push(alt);
                }
            }
        }
    }
    pairs
}

struct Tier1Params {
    ks: &'static [usize],
    ns: &'static [usize],
    max_len: usize,
    frontier_cap: usize,
}

fn tier1_params(kind: AlgorithmKind) -> Tier1Params {
    match kind {
        AlgorithmKind::Fifo | AlgorithmKind::Lru => Tier1Params {
            ks: &[1, 2, 3],
            ns: &[3, 4, 5],
            max_len: 14,
            frontier_cap: 50_000,
        },
        AlgorithmKind::Greedy | AlgorithmKind::LazyDc => Tier1Params {
            ks: &[1, 2, 3],
            ns: &[3, 4, 5, 6],
            max_len: 12,
            frontier_cap: 25_000,
        },
        AlgorithmKind::Balance | AlgorithmKind::Balance2 => Tier1Params {
            ks: &[1, 2, 3],
            ns: &[3, 4, 5],
            max_len: 10,
            frontier_cap: 20_000,
        },
        AlgorithmKind::Wfa => Tier1Params {
            ks: &[1, 2],
            ns: &[3, 4, 5],
            max_len: 9,
            frontier_cap: 8_000,
        },
        AlgorithmKind::Harmonic => Tier1Params {
            ks: &[1, 2],
            ns: &[3, 4],
            max_len: 6,
            frontier_cap: 4_000,
        },
    }
}

fn run_explore(
    algo_arg: AlgoArg,
    metric_arg: MetricArg,
    tier_arg: TierArg,
    seed: u64,
    witness_dir: &Path,
) -> Result<(), String> {
    let algos = algo_arg.resolve();
    let families = metric_arg.resolve();
    let run_t1 = matches!(tier_arg, TierArg::All | TierArg::Tier1);
    let run_t2 = matches!(tier_arg, TierArg::All | TierArg::Tier2);

    // Key: (algo, metric_family, k, init_mode) -> best SearchHit discovered.
    let mut best_hits: BTreeMap<(AlgorithmKind, &'static str, usize, &'static str), SearchHit> =
        BTreeMap::new();
    // Key: (algo, metric_family) -> top-10 near-misses.
    let mut near_misses_map: BTreeMap<(AlgorithmKind, &'static str), Vec<NearMiss>> =
        BTreeMap::new();

    for &algo in &algos {
        for &fam in &families {
            let applicable = match algo {
                AlgorithmKind::Fifo | AlgorithmKind::Lru => fam == MetricFamily::Uniform,
                AlgorithmKind::LazyDc => {
                    matches!(fam, MetricFamily::Line | MetricFamily::Tree)
                }
                _ => true,
            };
            if !applicable {
                continue;
            }

            println!(
                "Exploring algo={} metric={} (seed={seed})...",
                algo.as_str(),
                fam.as_str()
            );

            // --- Tier 1: Exact BFS ---
            if run_t1 {
                let p = tier1_params(algo);
                let cfg = ExactSearchConfig {
                    max_len: p.max_len,
                    stop_at_first_anomaly_len: true,
                    max_frontier_per_level: p.frontier_cap,
                    top_near_misses: 10,
                };
                for &n in p.ns {
                    let metrics = tier1_metrics(fam, n);
                    for metric in &metrics {
                        for &k in p.ks {
                            if k >= n {
                                continue;
                            }
                            for init in tier1_init_pairs(fam, n, k) {
                                let out = exact_bfs_search(algo, metric, &init, &cfg)?;
                                if let Some(hit) = out.best_anomaly {
                                    update_best_hit(&mut best_hits, fam.as_str(), hit);
                                }
                                let nm_entry =
                                    near_misses_map.entry((algo, fam.as_str())).or_default();
                                for nm in out.near_misses {
                                    insert_near_miss(nm_entry, nm, 10);
                                }
                            }
                        }
                    }
                }
            }

            // --- Tier 2: Randomized + Simulated Annealing ---
            if run_t2 {
                let (ns, ks, max_len, restarts, samples, sa_iters): (
                    &[usize],
                    &[usize],
                    usize,
                    usize,
                    usize,
                    usize,
                ) = match algo {
                    AlgorithmKind::Harmonic => (&[3, 4], &[1, 2], 10, 8, 20, 60),
                    AlgorithmKind::Wfa => (&[4, 5, 6], &[1, 2, 3], 25, 10, 25, 120),
                    _ => (&[4, 5, 6], &[1, 2, 3], 35, 16, 50, 250),
                };

                let mut sub_idx: u64 = 0;
                for &n in ns {
                    for &k in ks {
                        if k + 1 > n {
                            continue;
                        }
                        for mode in [InitMode::Colocated, InitMode::DistinctNested] {
                            sub_idx += 1;
                            let hcfg = HeuristicSearchConfig {
                                restarts,
                                random_samples_per_restart: samples,
                                sa_iterations: sa_iters,
                                min_len: 4.min(max_len),
                                max_len,
                                max_weight: 20,
                                seed: seed.wrapping_add(sub_idx.wrapping_mul(1009)),
                                top_near_misses: 10,
                            };
                            let out = heuristic_search(algo, fam, n, k, mode, &hcfg)?;
                            if let Some(hit) = out.best_anomaly {
                                update_best_hit(&mut best_hits, fam.as_str(), hit);
                            }
                            let nm_entry = near_misses_map.entry((algo, fam.as_str())).or_default();
                            for nm in out.near_misses {
                                insert_near_miss(nm_entry, nm, 10);
                            }
                        }
                    }
                }
            }
        }
    }

    // Post-process and write witnesses
    let mut written = 0usize;
    let mut counter_by_pair: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for ((algo, fam, k, mode_str), hit) in best_hits {
        let idx = counter_by_pair.entry((algo.as_str(), fam)).or_insert(0);
        *idx += 1;
        let id = format!(
            "{}_{}_k{}_{}_{:03}",
            algo.as_str().replace('-', "_"),
            fam,
            k,
            mode_str,
            *idx
        );
        let witness = finalize_witness(id.clone(), &hit, seed)?;
        let path = write_witness(witness_dir, &witness)?;
        println!(
            "  [WITNESS] {} -> {} (ratio={}, tag={:?}, cycle={})",
            path.display(),
            witness.id,
            witness.metrics.ratio,
            witness.tie_break_tag,
            witness.cycle_detected
        );
        written += 1;
    }

    // Write Tier 3 near-misses
    let mut nm_records = Vec::new();
    for ((_algo, fam), list) in near_misses_map {
        for nm in list {
            nm_records.push(NearMissRecord::from_near_miss(fam, &nm, seed));
        }
    }
    let nm_path = write_near_misses(witness_dir, &nm_records)?;
    println!(
        "Exploration complete: {written} witnesses written to '{}', {} near-miss records written to '{}'.",
        witness_dir.display(),
        nm_records.len(),
        nm_path.display()
    );
    Ok(())
}

fn update_best_hit(
    map: &mut BTreeMap<(AlgorithmKind, &'static str, usize, &'static str), SearchHit>,
    fam: &'static str,
    hit: SearchHit,
) {
    let key = (hit.algorithm, fam, hit.init.k, hit.init.mode.as_str());
    let replace = match map.get(&key) {
        None => true,
        Some(prev) => {
            hit.eval.cmp_ratio(&prev.eval) == std::cmp::Ordering::Greater
                || (hit.eval.cmp_ratio(&prev.eval) == std::cmp::Ordering::Equal
                    && hit.sequence.len() < prev.sequence.len())
        }
    };
    if replace {
        map.insert(key, hit);
    }
}

fn run_report(witness_dir: &Path, report_dir: &Path, emit_html: bool) -> Result<(), String> {
    let witnesses = load_witnesses(witness_dir)?;
    let near_misses = load_near_misses(witness_dir)?;

    let traj_dir = report_dir.join("trajectories");
    fs::create_dir_all(&traj_dir)
        .map_err(|e| format!("failed to create '{}': {e}", traj_dir.display()))?;

    let mut non_anomaly_count = 0usize;
    for w in &witnesses {
        let (svg, is_anomaly) = render_trajectory_svg_verified(w)?;
        if !is_anomaly {
            non_anomaly_count += 1;
            eprintln!(
                "warning: witness '{}' is NOT an anomaly (cost_k = {}, cost_k1 = {}, delta = {}); generated SVG is flagged NON-ANOMALY",
                w.id, w.metrics.cost_k, w.metrics.cost_k1, w.metrics.additive_diff
            );
        }
        let svg_path = traj_dir.join(format!("{}.svg", w.id));
        fs::write(&svg_path, svg)
            .map_err(|e| format!("failed to write '{}': {e}", svg_path.display()))?;
    }

    let md = render_summary_markdown(&witnesses, &near_misses);
    let summary_path = report_dir.join("summary.md");
    fs::write(&summary_path, md)
        .map_err(|e| format!("failed to write '{}': {e}", summary_path.display()))?;

    if non_anomaly_count > 0 {
        println!(
            "Report generated: '{}' and {} SVG trajectories in '{}' ({non_anomaly_count} flagged NON-ANOMALY).",
            summary_path.display(),
            witnesses.len(),
            traj_dir.display()
        );
    } else {
        println!(
            "Report generated: '{}' and {} SVG trajectories in '{}'.",
            summary_path.display(),
            witnesses.len(),
            traj_dir.display()
        );
    }

    if emit_html {
        let families_path = report_dir.join("ANOMALY_FAMILIES.md");
        let families = if families_path.exists() {
            Some(AnomalyFamiliesIndex::load_from_path(&families_path)?)
        } else {
            None
        };
        let suite_name = report_dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("report");
        let suite = SuiteSpec {
            slug: suite_name,
            title: &format!("Interactive Trace Report ({suite_name})"),
            short_title: suite_name,
            description: "Interactive step-by-step trace viewer generated directly from canonical exact-arithmetic witnesses.",
            witnesses: &witnesses,
            families: families.as_ref(),
        };
        let html_dir = report_dir.join("html");
        let summary = generate_single_suite_site(&html_dir, &suite)?;
        println!(
            "Interactive HTML explorer generated: '{}/index.html' ({} traces).",
            html_dir.display(),
            summary.traces_written
        );
    }
    Ok(())
}

fn run_generalize(
    input_witness_dir: &Path,
    seed: u64,
    max_weight: Distance,
    cycle_reps: usize,
    witness_dir: &Path,
    report_dir: &Path,
) -> Result<(), String> {
    let phase_a = load_witnesses(input_witness_dir)?;
    println!(
        "Loaded {} Phase A witnesses from '{}' — running algorithmic Phase B generalizer (seed={seed}, max_weight={max_weight})...",
        phase_a.len(),
        input_witness_dir.display()
    );
    let cfg = PhaseBConfig {
        seed,
        max_weight,
        cycle_reps,
        ..Default::default()
    };
    let witnesses = run_phase_b_generalizer(&phase_a, &cfg)?;

    // Clear stale JSON files in output witness_dir before writing the fresh Phase B suite.
    if witness_dir.exists() {
        for entry in fs::read_dir(witness_dir)
            .map_err(|e| format!("failed to read '{}': {e}", witness_dir.display()))?
        {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.extension().and_then(|s| s.to_str()) == Some("json") {
                let _ = fs::remove_file(&path);
            }
        }
    }

    for w in &witnesses {
        let path = write_witness(witness_dir, w)?;
        println!(
            "  [PHASE-B] {} -> {} (len={}, cost {} -> {}, rho={}, delta={}, tag={:?}, cycle={})",
            path.display(),
            w.id,
            w.sequence.len(),
            w.metrics.cost_k,
            w.metrics.cost_k1,
            w.metrics.ratio,
            w.metrics.additive_diff,
            w.tie_break_tag,
            w.cycle_detected
        );
    }

    // Clear stale SVGs before rendering the new Phase B report.
    let traj_dir = report_dir.join("trajectories");
    if traj_dir.exists() {
        for entry in fs::read_dir(&traj_dir)
            .map_err(|e| format!("failed to read '{}': {e}", traj_dir.display()))?
        {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.extension().and_then(|s| s.to_str()) == Some("svg") {
                let _ = fs::remove_file(&path);
            }
        }
    }

    run_report(witness_dir, report_dir, false)
}

fn run_site(
    output_dir: &Path,
    phase_a_dir: &Path,
    phase_b_dir: &Path,
    llm_dir: &Path,
    llm_families_md: &Path,
) -> Result<(), String> {
    let load_optional =
        |dir: &Path, label: &str| -> Result<Vec<k_server_anomalies::search::Witness>, String> {
            if !dir.exists() {
                println!("  [SKIP] {label}: directory '{}' not found", dir.display());
                return Ok(Vec::new());
            }
            let list = load_witnesses(dir)?;
            if list.is_empty() {
                println!(
                    "  [SKIP] {label}: no witness JSON files in '{}'",
                    dir.display()
                );
            } else {
                println!(
                    "  [LOAD] {label}: {} witnesses from '{}'",
                    list.len(),
                    dir.display()
                );
            }
            Ok(list)
        };

    let phase_a_witnesses = load_optional(phase_a_dir, "Phase A")?;
    let phase_b_witnesses = load_optional(phase_b_dir, "Phase B (Generalized)")?;
    let llm_witnesses = load_optional(llm_dir, "Post-Phase-B (LLM Families)")?;

    let llm_families = if !llm_witnesses.is_empty() && llm_families_md.exists() {
        let idx = AnomalyFamiliesIndex::load_from_path(llm_families_md)?;
        println!(
            "  [LOAD] LLM rationales: {} families parsed from '{}'",
            idx.by_witness.len(),
            llm_families_md.display()
        );
        Some(idx)
    } else {
        None
    };

    let mut suites = Vec::new();
    if !phase_a_witnesses.is_empty() {
        suites.push(SuiteSpec {
            slug: "phase_a",
            title: "Phase A — Exploration Sweep",
            short_title: "Phase A",
            description: "Automated Tier 1 exact BFS and Tier 2 heuristic/SA discovery sweep across all v1 algorithms, metric families, and initial configuration regimes.",
            witnesses: &phase_a_witnesses,
            families: None,
        });
    }
    if !phase_b_witnesses.is_empty() {
        suites.push(SuiteSpec {
            slug: "phase_b",
            title: "Phase B — Deterministic Generalization",
            short_title: "Phase B",
            description: "Witness-agnostic ratio maximization (weight scaling & coupled SA) and positive-Δ cycle / horizon extension per (algorithm, metric_family) pair.",
            witnesses: &phase_b_witnesses,
            families: None,
        });
    }
    if !llm_witnesses.is_empty() {
        suites.push(SuiteSpec {
            slug: "llm",
            title: "Post-Phase-B — LLM Parameterized Input Families",
            short_title: "LLM Families",
            description: "Clean parameterized anomaly input families synthesized from Phase B results, verified under exact replay, and paired with mathematical rationales.",
            witnesses: &llm_witnesses,
            families: llm_families.as_ref(),
        });
    }

    if suites.is_empty() {
        return Err(
            "no witnesses found in any configured suite directory; run `explore`, `generalize`, or populate `witnesses_llm/` first"
                .to_string(),
        );
    }

    let summary = generate_multi_suite_site(output_dir, &suites)?;
    if summary.non_anomaly_count > 0 {
        println!(
            "Interactive HTML site generated in '{}': {} suites, {} traces ({} flagged NON-ANOMALY). Open '{}/index.html'.",
            output_dir.display(),
            summary.suites_written,
            summary.traces_written,
            summary.non_anomaly_count,
            output_dir.display()
        );
    } else {
        println!(
            "Interactive HTML site generated in '{}': {} suites, {} traces. Open '{}/index.html'.",
            output_dir.display(),
            summary.suites_written,
            summary.traces_written,
            output_dir.display()
        );
    }
    Ok(())
}
