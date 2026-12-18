//! Tier 2 randomized sampling and exact-arithmetic simulated annealing / evolutionary search.
//!
//! Operates strictly with exact integer and `BigRational` arithmetic (zero floating-point
//! operations), mutating both request sequences and metric edge weights while preserving
//! all metric axioms (via positive gaps on Lines, positive edge weights on Trees, and
//! Floyd-Warshall closure on General metrics).

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::Zero;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use rayon::prelude::*;

use crate::algo::{AlgorithmKind, ExactEvaluation, InitMode, InitialConfigPair, evaluate_sequence};
use crate::metric::{
    Distance, GeneralMetric, LineMetric, Metric, MetricSpace, TreeMetric, UniformMetric, VertexId,
};
use crate::search::exact::insert_near_miss;
use crate::search::{NearMiss, SearchHit, SearchOutcome};

/// Metric family selector for Tier 2 randomized generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricFamily {
    Uniform,
    Line,
    Tree,
    General,
}

impl MetricFamily {
    /// Canonical lowercase name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Uniform => "uniform",
            Self::Line => "line",
            Self::Tree => "tree",
            Self::General => "general",
        }
    }

    /// All metric families in v1.
    pub fn all() -> &'static [MetricFamily] {
        &[Self::Uniform, Self::Line, Self::Tree, Self::General]
    }
}

/// Configuration for Tier 2 randomized + simulated annealing search.
#[derive(Debug, Clone)]
pub struct HeuristicSearchConfig {
    /// Number of independent random restarts (parallelized via `rayon` with deterministic seeds).
    pub restarts: usize,
    /// Number of random sequences evaluated per random metric before annealing.
    pub random_samples_per_restart: usize,
    /// Number of simulated annealing / evolutionary mutation iterations per restart.
    pub sa_iterations: usize,
    /// Minimum / maximum sequence length.
    pub min_len: usize,
    pub max_len: usize,
    /// Maximum integer edge weight when generating/mutating weighted metrics.
    pub max_weight: Distance,
    /// Deterministic master RNG seed.
    pub seed: u64,
    /// Top near-miss sequences retained if no anomaly is found.
    pub top_near_misses: usize,
}

impl Default for HeuristicSearchConfig {
    fn default() -> Self {
        Self {
            restarts: 24,
            random_samples_per_restart: 80,
            sa_iterations: 400,
            min_len: 4,
            max_len: 30,
            max_weight: 20,
            seed: 42,
            top_near_misses: 10,
        }
    }
}

/// Generates a random valid metric space in the requested family with `n` vertices.
pub fn random_metric<R: Rng>(
    family: MetricFamily,
    n: usize,
    max_weight: Distance,
    rng: &mut R,
) -> MetricSpace {
    let w_hi = max_weight.max(2);
    match family {
        MetricFamily::Uniform => {
            MetricSpace::Uniform(UniformMetric::new(n).expect("n >= 1 required"))
        }
        MetricFamily::Line => {
            let gaps: Vec<Distance> = (0..n.saturating_sub(1))
                .map(|_| rng.gen_range(1..=w_hi))
                .collect();
            MetricSpace::Line(LineMetric::from_gaps(&gaps).expect("positive gaps form valid line"))
        }
        MetricFamily::Tree => {
            // Mix random stars and random labeled trees so both star and deep-branch topologies are covered.
            if n >= 3 && rng.gen_bool(0.35) {
                let weights: Vec<Distance> =
                    (0..(n - 1)).map(|_| rng.gen_range(1..=w_hi)).collect();
                MetricSpace::Tree(TreeMetric::star(&weights).expect("valid star"))
            } else {
                let mut edges = Vec::with_capacity(n.saturating_sub(1));
                for v in 1..n {
                    let parent = rng.gen_range(0..v);
                    let w = rng.gen_range(1..=w_hi);
                    edges.push((parent, v, w));
                }
                MetricSpace::Tree(TreeMetric::new(n, edges).expect("valid tree"))
            }
        }
        MetricFamily::General => {
            // Mix weighted cycles and dense random graphs closed under Floyd-Warshall.
            if n >= 3 && rng.gen_bool(0.25) {
                let weights: Vec<Distance> = (0..n).map(|_| rng.gen_range(1..=w_hi)).collect();
                MetricSpace::General(GeneralMetric::weighted_cycle(&weights).expect("valid cycle"))
            } else {
                let mut mat = vec![vec![0; n]; n];
                for i in 0..n {
                    for j in (i + 1)..n {
                        let w = rng.gen_range(1..=w_hi);
                        mat[i][j] = w;
                        mat[j][i] = w;
                    }
                }
                MetricSpace::General(
                    GeneralMetric::from_matrix_closed(mat).expect("closed matrix is valid metric"),
                )
            }
        }
    }
}

/// Generates a random non-stuttering request sequence (no consecutive identical requests).
pub fn random_sequence<R: Rng>(n: usize, len: usize, rng: &mut R) -> Vec<VertexId> {
    if n == 0 || len == 0 {
        return Vec::new();
    }
    let mut seq = Vec::with_capacity(len);
    let mut prev = None;
    for _ in 0..len {
        let req = if n == 1 {
            0
        } else {
            loop {
                let cand = rng.gen_range(0..n);
                if Some(cand) != prev {
                    break cand;
                }
            }
        };
        seq.push(req);
        prev = Some(req);
    }
    seq
}

/// Removes consecutive duplicate requests (`r_t == r_{t-1}`) from a sequence.
pub fn dedup_consecutive(seq: &mut Vec<VertexId>) {
    seq.dedup();
}

/// Applies one random sequence mutation (insert, delete, substitute, or swap).
fn mutate_sequence<R: Rng>(
    seq: &[VertexId],
    n: usize,
    min_len: usize,
    max_len: usize,
    rng: &mut R,
) -> Vec<VertexId> {
    let mut out = seq.to_vec();
    if out.is_empty() {
        return random_sequence(n, min_len.max(1), rng);
    }
    let op = rng.gen_range(0..4);
    match op {
        0 if out.len() < max_len => {
            // Insert
            let pos = rng.gen_range(0..=out.len());
            let v = rng.gen_range(0..n);
            out.insert(pos, v);
        }
        1 if out.len() > min_len => {
            // Delete
            let pos = rng.gen_range(0..out.len());
            out.remove(pos);
        }
        2 if out.len() >= 2 => {
            // Swap two positions
            let a = rng.gen_range(0..out.len());
            let b = rng.gen_range(0..out.len());
            out.swap(a, b);
        }
        _ => {
            // Substitute
            let pos = rng.gen_range(0..out.len());
            let v = rng.gen_range(0..n);
            out[pos] = v;
        }
    }
    dedup_consecutive(&mut out);
    if out.is_empty() {
        out.push(rng.gen_range(0..n));
    }
    out
}

/// Applies one random positive-integer weight mutation to a metric space while keeping
/// all metric axioms valid.
fn mutate_metric<R: Rng>(metric: &MetricSpace, max_weight: Distance, rng: &mut R) -> MetricSpace {
    let w_hi = max_weight.max(2);
    match metric {
        MetricSpace::Uniform(_) => metric.clone(),
        MetricSpace::Line(line) => {
            let coords = line.coordinates();
            if coords.len() < 2 {
                return metric.clone();
            }
            let mut gaps: Vec<Distance> = coords.windows(2).map(|w| w[1] - w[0]).collect();
            let idx = rng.gen_range(0..gaps.len());
            let delta = rng.gen_range(-3..=3);
            gaps[idx] = (gaps[idx] + delta).clamp(1, w_hi * 2);
            MetricSpace::Line(LineMetric::from_gaps(&gaps).expect("clamped gaps valid"))
        }
        MetricSpace::Tree(tree) => {
            let mut edges = tree.edges().to_vec();
            if edges.is_empty() {
                return metric.clone();
            }
            let idx = rng.gen_range(0..edges.len());
            let delta = rng.gen_range(-3..=3);
            edges[idx].2 = (edges[idx].2 + delta).clamp(1, w_hi * 2);
            MetricSpace::Tree(TreeMetric::new(tree.num_vertices(), edges).expect("valid tree"))
        }
        MetricSpace::General(g) => {
            let n = g.num_vertices();
            if n < 2 {
                return metric.clone();
            }
            let mut mat = g.distance_matrix();
            let i = rng.gen_range(0..n);
            let mut j = rng.gen_range(0..(n - 1));
            if j >= i {
                j += 1;
            }
            let delta = rng.gen_range(-3..=3);
            let new_w = (mat[i][j] + delta).clamp(1, w_hi * 2);
            mat[i][j] = new_w;
            mat[j][i] = new_w;
            MetricSpace::General(
                GeneralMetric::from_matrix_closed(mat).expect("closed matrix valid"),
            )
        }
    }
}

/// Builds a valid random `InitialConfigPair` for `(n, k, mode)`.
pub fn random_init_pair<R: Rng>(
    n: usize,
    k: usize,
    mode: InitMode,
    rng: &mut R,
) -> InitialConfigPair {
    match mode {
        InitMode::Colocated => {
            let origin = rng.gen_range(0..n);
            InitialConfigPair::colocated(k, origin)
        }
        InitMode::DistinctNested => {
            let mut verts: Vec<VertexId> = (0..n).collect();
            // Fisher-Yates partial shuffle for k + 1 distinct vertices.
            for i in 0..(k + 1).min(n) {
                let j = rng.gen_range(i..n);
                verts.swap(i, j);
            }
            let base = verts[0..k].to_vec();
            let extra = verts[k];
            InitialConfigPair::distinct_nested(base, extra)
        }
    }
}

/// Exact-arithmetic simulated annealing acceptance rule (zero floating-point operations).
///
/// Always accepts moves that improve or tie `ratio`. Accepts worse moves with an exact
/// rational probability that decays linearly to zero over `total_iters`, provided the
/// candidate ratio does not drop below `(1 - temp) * current_ratio`.
fn accept_exact_sa<R: Rng>(
    current: &ExactEvaluation,
    candidate: &ExactEvaluation,
    iter: usize,
    total_iters: usize,
    rng: &mut R,
) -> bool {
    if candidate.cmp_ratio(current) != std::cmp::Ordering::Less {
        return true;
    }
    if total_iters == 0 || iter >= total_iters {
        return false;
    }
    let remaining = (total_iters - iter) as u32;
    let total = total_iters as u32;
    // Allow occasional exploration jumps early in the schedule (max prob 1/4 decaying to 0).
    let Some(cur_r) = &current.ratio else {
        return false;
    };
    let Some(cand_r) = &candidate.ratio else {
        return true;
    };
    if cand_r.is_zero() {
        return false;
    }
    // Accept only if cand_r >= cur_r * (3*total - remaining) / (3*total) and random coin flips true.
    let floor_factor =
        BigRational::new(BigInt::from(3 * total - remaining), BigInt::from(3 * total));
    if cand_r >= &(cur_r * floor_factor) {
        rng.gen_ratio(remaining, 4 * total)
    } else {
        false
    }
}

/// Runs Tier 2 randomized sampling + simulated annealing search for `(kind, family, n, k, mode)`.
pub fn heuristic_search(
    kind: AlgorithmKind,
    family: MetricFamily,
    n: usize,
    k: usize,
    mode: InitMode,
    config: &HeuristicSearchConfig,
) -> Result<SearchOutcome, String> {
    if mode == InitMode::DistinctNested && n < k + 1 {
        return Ok(SearchOutcome {
            best_anomaly: None,
            near_misses: Vec::new(),
            states_evaluated: 0,
        });
    }

    // Parallelize independent restarts with deterministic derived seeds.
    let restart_results: Vec<Result<SearchOutcome, String>> = (0..config.restarts)
        .into_par_iter()
        .map(|restart_idx| {
            // Mix master seed and restart index deterministically via SplitMix64-style constant.
            let worker_seed = config
                .seed
                .wrapping_add((restart_idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let mut rng = StdRng::seed_from_u64(worker_seed);

            let mut metric = random_metric(family, n, config.max_weight, &mut rng);
            if !kind.supports_metric(&metric) {
                return Ok(SearchOutcome {
                    best_anomaly: None,
                    near_misses: Vec::new(),
                    states_evaluated: 0,
                });
            }

            let init = random_init_pair(n, k, mode, &mut rng);
            let mut states_evaluated: u64 = 0;
            let mut best_anomaly: Option<SearchHit> = None;
            let mut near_misses: Vec<NearMiss> = Vec::new();

            // Phase 1: Random sampling to seed the annealing state.
            let mut cur_seq = random_sequence(n, config.min_len, &mut rng);
            let (mut cur_eval, _) = evaluate_sequence(kind, &metric, &init, &cur_seq, false)?;
            states_evaluated += 1;

            for _ in 0..config.random_samples_per_restart {
                let len = rng.gen_range(config.min_len..=config.max_len);
                let seq = random_sequence(n, len, &mut rng);
                let (eval, _) = evaluate_sequence(kind, &metric, &init, &seq, false)?;
                states_evaluated += 1;

                record_candidate(
                    kind,
                    &metric,
                    &init,
                    &seq,
                    &eval,
                    &mut best_anomaly,
                    &mut near_misses,
                    config.top_near_misses,
                );

                if eval.cmp_ratio(&cur_eval) == std::cmp::Ordering::Greater {
                    cur_seq = seq;
                    cur_eval = eval;
                }
            }

            // Phase 2: Joint simulated annealing over sequence + metric edge weights.
            for iter in 0..config.sa_iterations {
                let mutate_weights = !matches!(family, MetricFamily::Uniform) && rng.gen_bool(0.25);
                let (cand_metric, cand_seq) = if mutate_weights {
                    (
                        mutate_metric(&metric, config.max_weight, &mut rng),
                        cur_seq.clone(),
                    )
                } else {
                    (
                        metric.clone(),
                        mutate_sequence(&cur_seq, n, config.min_len, config.max_len, &mut rng),
                    )
                };

                let (cand_eval, _) =
                    evaluate_sequence(kind, &cand_metric, &init, &cand_seq, false)?;
                states_evaluated += 1;

                record_candidate(
                    kind,
                    &cand_metric,
                    &init,
                    &cand_seq,
                    &cand_eval,
                    &mut best_anomaly,
                    &mut near_misses,
                    config.top_near_misses,
                );

                if accept_exact_sa(&cur_eval, &cand_eval, iter, config.sa_iterations, &mut rng) {
                    metric = cand_metric;
                    cur_seq = cand_seq;
                    cur_eval = cand_eval;
                }
            }

            Ok(SearchOutcome {
                best_anomaly,
                near_misses,
                states_evaluated,
            })
        })
        .collect();

    // Deterministically merge worker outcomes in restart order.
    let mut merged_anomaly: Option<SearchHit> = None;
    let mut merged_near_misses: Vec<NearMiss> = Vec::new();
    let mut total_evals: u64 = 0;

    for res in restart_results {
        let out = res?;
        total_evals += out.states_evaluated;
        if let Some(hit) = out.best_anomaly {
            let replace = match &merged_anomaly {
                None => true,
                Some(prev) => {
                    hit.eval.cmp_ratio(&prev.eval) == std::cmp::Ordering::Greater
                        || (hit.eval.cmp_ratio(&prev.eval) == std::cmp::Ordering::Equal
                            && hit.sequence.len() < prev.sequence.len())
                }
            };
            if replace {
                merged_anomaly = Some(hit);
            }
        }
        for nm in out.near_misses {
            insert_near_miss(&mut merged_near_misses, nm, config.top_near_misses);
        }
    }

    Ok(SearchOutcome {
        best_anomaly: merged_anomaly,
        near_misses: merged_near_misses,
        states_evaluated: total_evals,
    })
}

#[allow(clippy::too_many_arguments)]
fn record_candidate(
    kind: AlgorithmKind,
    metric: &MetricSpace,
    init: &InitialConfigPair,
    seq: &[VertexId],
    eval: &ExactEvaluation,
    best_anomaly: &mut Option<SearchHit>,
    near_misses: &mut Vec<NearMiss>,
    top_near_misses: usize,
) {
    if eval.is_anomaly() {
        let replace = match best_anomaly {
            None => true,
            Some(prev) => {
                eval.cmp_ratio(&prev.eval) == std::cmp::Ordering::Greater
                    || (eval.cmp_ratio(&prev.eval) == std::cmp::Ordering::Equal
                        && seq.len() < prev.sequence.len())
            }
        };
        if replace {
            *best_anomaly = Some(SearchHit {
                algorithm: kind,
                metric: metric.clone(),
                init: init.clone(),
                sequence: seq.to_vec(),
                eval: eval.clone(),
            });
        }
    } else if !eval.cost_k.is_zero() && top_near_misses > 0 {
        insert_near_miss(
            near_misses,
            NearMiss {
                algorithm: kind,
                metric_label: metric.label(),
                k: init.k,
                init_mode: init.mode,
                initial_k: init.initial_k.clone(),
                initial_k1: init.initial_k1.clone(),
                sequence: seq.to_vec(),
                eval: eval.clone(),
            },
            top_near_misses,
        );
    }
}
