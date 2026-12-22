//! Algorithmic Phase B Generalizer: Ratio Maximization & Continuous-Exploitation Cycle Discovery.
//!
//! Operates **entirely algorithmically** on Phase A witness JSON files loaded from `--witness-dir`
//! with **zero hardcoded metrics, sequences, or algorithm-specific templates**:
//!
//! 1. **Ratio Maximization (`optimize_witness_ratio`):**
//!    - Extracts each witness's independent metric parameters (line gaps, tree edge weights, or
//!      general distance matrix entries) and runs exact-arithmetic coordinate ascent + multiplicative
//!      weight scaling up to `max_weight`, preserving all metric axioms.
//!    - Follows with joint metric + sequence exact-rational simulated annealing / hill-climbing
//!      (insert, delete, substitute, swap, and subblock-repeat mutations) to maximize exact $\rho$.
//! 2. **Algorithmic Cycle Discovery & Extension (`discover_and_extend_cycle`):**
//!    - For deterministic algorithms, constructs the reachable joint canonical state graph
//!      $G = (V, E)$ via BFS from the witness's initial configuration (seeded with the witness's
//!      own trajectory) and runs exact-integer Bellman-Ford + exact-rational binary search to
//!      extract the **maximum-ratio positive-$\Delta$ cycle** (detecting $\rho = \infty$ zero-cost-$k$
//!      cycles first, then maximizing $\sum c_{k+1} / \sum c_k > 1$).
//!    - Computes the shortest prefix from the initial state to any entry vertex of the cycle and
//!      extends the sequence to `prefix + cycle^R`.
//!    - For randomized / non-cyclic algorithms (e.g., `harmonic`), applies greedy $\Delta$-horizon
//!      extension, appending the request maximizing exact step $\delta_t > 0$ until peak $\Delta$.

use std::collections::{BTreeMap, HashMap, VecDeque};

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{Signed, Zero};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use rayon::prelude::*;

use crate::algo::{
    AlgoStateKey, AlgorithmKind, DeterministicAlgo, ExactEvaluation, HarmonicAlgo,
    InitialConfigPair, KServerAlgo, evaluate_sequence,
};
use crate::metric::{
    Distance, GeneralMetric, LineMetric, Metric, MetricSpace, TreeMetric, VertexId,
};
use crate::report::{detect_cycle, evaluate_hit, tag_tie_breaking};
use crate::search::{SearchHit, Witness, WitnessMetrics};

/// Configuration for the algorithmic Phase B generalizer.
#[derive(Debug, Clone)]
pub struct PhaseBConfig {
    /// Deterministic master RNG seed.
    pub seed: u64,
    /// Upper bound on integer edge weights / gaps during ratio maximization.
    pub max_weight: Distance,
    /// Number of joint metric+sequence SA iterations per seed witness.
    pub sa_iterations: usize,
    /// Maximum sequence length allowed during ratio-maximization SA.
    pub max_sa_len: usize,
    /// Maximum reachable joint states explored during BFS cycle discovery.
    pub max_cycle_states: usize,
    /// Target number of cycle repetitions when extending a discovered cycle.
    pub cycle_reps: usize,
    /// Maximum total sequence length for extended cyclic / horizon witnesses (keeps SVGs readable).
    pub max_extended_len: usize,
}

impl Default for PhaseBConfig {
    fn default() -> Self {
        Self {
            seed: 42,
            max_weight: 200,
            sa_iterations: 450,
            max_sa_len: 28,
            max_cycle_states: 1_500,
            cycle_reps: 3,
            max_extended_len: 36,
        }
    }
}

/// Reconstructs `(AlgorithmKind, MetricSpace, InitialConfigPair, Vec<VertexId>)` from a Phase A
/// `Witness` loaded from disk.
pub fn witness_to_hit(w: &Witness) -> Result<SearchHit, String> {
    let algo = AlgorithmKind::parse(&w.algorithm)?;
    let metric = MetricSpace::from_spec(&w.metric).map_err(|e| e.to_string())?;
    let init = InitialConfigPair {
        mode: w.init_mode,
        k: w.k,
        initial_k: w.initial_k.clone(),
        initial_k1: w.initial_k1.clone(),
    };
    evaluate_hit(algo, metric, init, w.sequence.clone())
}

/// Builds a canonical `Witness` from a `SearchHit` without deleting repeated cycle steps.
pub fn hit_to_witness(
    id: impl Into<String>,
    hit: &SearchHit,
    seed: u64,
) -> Result<Witness, String> {
    let id = id.into();
    let tie_break_tag = tag_tie_breaking(hit, seed, 8)?;
    let cycle_detected = detect_cycle(hit)?;
    let (eval, trace) =
        evaluate_sequence(hit.algorithm, &hit.metric, &hit.init, &hit.sequence, true)?;

    Ok(Witness {
        id,
        algorithm: hit.algorithm.as_str().to_string(),
        metric: hit.metric.to_spec(),
        k: hit.init.k,
        init_mode: hit.init.mode,
        initial_k: hit.init.initial_k.clone(),
        initial_k1: hit.init.initial_k1.clone(),
        sequence: hit.sequence.clone(),
        metrics: WitnessMetrics::from(&eval),
        tie_break_tag,
        cycle_detected,
        seed,
        trace,
    })
}

/// Extracts the independent positive integer edge/gap weights of a metric space.
fn extract_metric_params(metric: &MetricSpace) -> Vec<Distance> {
    match metric {
        MetricSpace::Uniform(_) => Vec::new(),
        MetricSpace::Line(line) => {
            let coords = line.coordinates();
            coords.windows(2).map(|w| w[1] - w[0]).collect()
        }
        MetricSpace::Tree(tree) => tree.edges().iter().map(|&(_, _, w)| w).collect(),
        MetricSpace::General(g) => {
            let n = g.num_vertices();
            let mut params = Vec::with_capacity(n * (n.saturating_sub(1)) / 2);
            for i in 0..n {
                for j in (i + 1)..n {
                    params.push(g.dist(i, j));
                }
            }
            params
        }
    }
}

/// Rebuilds a valid `MetricSpace` from modified positive integer parameters (preserving topology
/// for lines and trees, and closing under Floyd-Warshall for general metrics).
fn rebuild_metric_from_params(template: &MetricSpace, params: &[Distance]) -> Option<MetricSpace> {
    if params.iter().any(|&w| w <= 0) {
        return None;
    }
    match template {
        MetricSpace::Uniform(_) => Some(template.clone()),
        MetricSpace::Line(_) => LineMetric::from_gaps(params).ok().map(MetricSpace::Line),
        MetricSpace::Tree(tree) => {
            let edges: Vec<(VertexId, VertexId, Distance)> = tree
                .edges()
                .iter()
                .zip(params.iter())
                .map(|(&(u, v, _), &w)| (u, v, w))
                .collect();
            TreeMetric::new(tree.num_vertices(), edges)
                .ok()
                .map(MetricSpace::Tree)
        }
        MetricSpace::General(g) => {
            let n = g.num_vertices();
            let mut mat = vec![vec![0; n]; n];
            let mut idx = 0usize;
            for i in 0..n {
                for j in (i + 1)..n {
                    mat[i][j] = params[idx];
                    mat[j][i] = params[idx];
                    idx += 1;
                }
            }
            GeneralMetric::from_matrix_closed(mat)
                .ok()
                .map(MetricSpace::General)
        }
    }
}

/// Compares two evaluations by exact ratio (higher is better), breaking ties by higher additive
/// difference $\Delta$.
fn is_strictly_better_ratio(cand: &ExactEvaluation, best: &ExactEvaluation) -> bool {
    match cand.cmp_ratio(best) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Equal => cand.additive_diff > best.additive_diff,
        std::cmp::Ordering::Less => false,
    }
}

/// Stage 1: Algorithmically maximizes the multiplicative ratio $\rho$ starting from a Phase A
/// `SearchHit`, via:
/// 1. Exact-arithmetic coordinate ascent + multiplicative edge-weight scaling up to `max_weight`.
/// 2. Joint metric + sequence local search / exact-rational SA (including subblock repetition).
pub fn optimize_witness_ratio(
    seed_hit: &SearchHit,
    cfg: &PhaseBConfig,
    seed: u64,
) -> Result<SearchHit, String> {
    let mut best = seed_hit.clone();

    // --- Pass 1A: Exact coordinate ascent & multiplicative scaling on metric parameters ---
    if !matches!(best.metric, MetricSpace::Uniform(_)) {
        let mut params = extract_metric_params(&best.metric);
        let max_w = cfg.max_weight.max(2);

        for _round in 0..4 {
            let mut improved = false;

            // 1. Try single-parameter amplification / shrinkage (e.g., pushing large gaps up and
            //    small gaps down to 1).
            for i in 0..params.len() {
                let orig = params[i];
                let candidates = [
                    1,
                    (orig / 2).max(1),
                    (orig - 1).max(1),
                    (orig + 1).min(max_w),
                    (orig * 2).min(max_w),
                    (orig * 4).min(max_w),
                    max_w,
                ];
                let mut best_val = orig;
                for &val in &candidates {
                    if val == orig {
                        continue;
                    }
                    params[i] = val;
                    if let Some(m) = rebuild_metric_from_params(&best.metric, &params)
                        && let Ok((eval, _)) =
                            evaluate_sequence(best.algorithm, &m, &best.init, &best.sequence, false)
                        && is_strictly_better_ratio(&eval, &best.eval)
                    {
                        best.metric = m;
                        best.eval = eval;
                        best_val = val;
                        improved = true;
                    }
                }
                params[i] = best_val;
            }

            // 2. Try coupled scaling: scale all parameters above the median up while leaving
            //    small parameters fixed (discovers extreme-aspect-ratio metric limits automatically).
            if params.len() >= 2 {
                let mut sorted = params.clone();
                sorted.sort_unstable();
                let pivot = sorted[sorted.len() / 2];
                for mult in [2i64, 4, 8] {
                    let scaled: Vec<Distance> = params
                        .iter()
                        .map(|&w| {
                            if w > pivot {
                                (w.saturating_mul(mult)).min(max_w)
                            } else {
                                w
                            }
                        })
                        .collect();
                    if scaled != params
                        && let Some(m) = rebuild_metric_from_params(&best.metric, &scaled)
                        && let Ok((eval, _)) =
                            evaluate_sequence(best.algorithm, &m, &best.init, &best.sequence, false)
                        && is_strictly_better_ratio(&eval, &best.eval)
                    {
                        best.metric = m;
                        best.eval = eval;
                        params = scaled;
                        improved = true;
                    }
                }
            }

            if !improved {
                break;
            }
        }
    }

    // --- Pass 1B: Joint metric + sequence exact-rational SA / local search ---
    let mut rng = StdRng::seed_from_u64(seed ^ 0x51A0_B005_7777_1234);
    let mut cur = best.clone();
    let n = cur.metric.num_vertices();
    let max_len = match cur.algorithm {
        AlgorithmKind::Harmonic => cfg.max_sa_len.min(10),
        AlgorithmKind::Wfa => cfg.max_sa_len.min(18),
        _ => cfg.max_sa_len,
    };
    let iters = match cur.algorithm {
        AlgorithmKind::Harmonic => cfg.sa_iterations.min(80),
        AlgorithmKind::Wfa => cfg.sa_iterations.min(160),
        _ => cfg.sa_iterations,
    };

    for iter in 0..iters {
        let mut cand_metric = cur.metric.clone();
        let mut cand_seq = cur.sequence.clone();

        let mutate_w = !matches!(cand_metric, MetricSpace::Uniform(_)) && rng.gen_bool(0.45);
        let mutate_s = !mutate_w || rng.gen_bool(0.55);

        if mutate_w {
            let mut params = extract_metric_params(&cand_metric);
            if !params.is_empty() {
                let idx = rng.gen_range(0..params.len());
                let cur_w = params[idx];
                let new_w = match rng.gen_range(0..4) {
                    0 => (cur_w * 2).min(cfg.max_weight),
                    1 => (cur_w / 2).max(1),
                    2 => {
                        let delta = rng.gen_range(-8i64..=8i64);
                        (cur_w + delta).clamp(1, cfg.max_weight)
                    }
                    _ => rng.gen_range(1..=cfg.max_weight),
                };
                params[idx] = new_w;
                if let Some(m) = rebuild_metric_from_params(&cand_metric, &params) {
                    cand_metric = m;
                }
            }
        }

        if mutate_s && n > 1 {
            cand_seq = mutate_sequence_phase_b(&cand_seq, n, max_len, &mut rng);
        }

        if cand_seq.is_empty() {
            continue;
        }
        let Ok((cand_eval, _)) =
            evaluate_sequence(cur.algorithm, &cand_metric, &cur.init, &cand_seq, false)
        else {
            continue;
        };

        let accept = if is_strictly_better_ratio(&cand_eval, &cur.eval) {
            true
        } else if cand_eval.is_anomaly() {
            // Exact-rational SA acceptance probability: accept small regressions early on.
            let num_left = (iters - iter) as i64;
            let temp = BigRational::new(BigInt::from(num_left), BigInt::from((iters * 8) as i64));
            let gap = match (&cur.eval.ratio, &cand_eval.ratio) {
                (Some(r_cur), Some(r_cand)) => r_cur - r_cand,
                _ => BigRational::from_integer(BigInt::from(100)),
            };
            gap <= temp && rng.gen_bool(0.15)
        } else {
            false
        };

        if accept {
            cur.metric = cand_metric;
            cur.sequence = cand_seq;
            cur.eval = cand_eval;
            if is_strictly_better_ratio(&cur.eval, &best.eval) {
                best = cur.clone();
            }
        }
    }

    Ok(best)
}

/// Sequence mutations for Phase B, including subblock repetition (enables discovering longer
/// bounce/oscillation patterns without hardcoding).
fn mutate_sequence_phase_b<R: Rng>(
    seq: &[VertexId],
    n: usize,
    max_len: usize,
    rng: &mut R,
) -> Vec<VertexId> {
    let mut out = seq.to_vec();
    if out.is_empty() {
        return vec![rng.gen_range(0..n)];
    }
    match rng.gen_range(0..5) {
        0 if out.len() < max_len => {
            let pos = rng.gen_range(0..=out.len());
            out.insert(pos, rng.gen_range(0..n));
        }
        1 if out.len() > 1 => {
            let pos = rng.gen_range(0..out.len());
            out.remove(pos);
        }
        2 if out.len() >= 2 => {
            let a = rng.gen_range(0..out.len());
            let b = rng.gen_range(0..out.len());
            out.swap(a, b);
        }
        3 if out.len() >= 2 && out.len() + 2 <= max_len => {
            // Repeat a short contiguous subblock (length 2..=4) to explore oscillation growth.
            let block_len = rng.gen_range(2..=out.len().min(4));
            let start = rng.gen_range(0..=(out.len() - block_len));
            let block = out[start..start + block_len].to_vec();
            let ins = rng.gen_range(0..=out.len());
            let avail = max_len - out.len();
            let take = block.len().min(avail);
            out.splice(ins..ins, block[..take].iter().copied());
        }
        _ => {
            let pos = rng.gen_range(0..out.len());
            out[pos] = rng.gen_range(0..n);
        }
    }
    out.dedup();
    out
}

/// Result of algorithmic cycle discovery on a deterministic joint state graph.
#[derive(Debug, Clone)]
pub struct DiscoveredCycle {
    /// Shortest request prefix from the initial state to the cycle entry state.
    pub prefix: Vec<VertexId>,
    /// Exact repeating cycle of requests with net positive $\Delta$.
    pub cycle: Vec<VertexId>,
    /// Exact total $k$-server cost around one pass of `cycle`.
    pub cycle_cost_k: Distance,
    /// Exact total $(k+1)$-server cost around one pass of `cycle`.
    pub cycle_cost_k1: Distance,
}

impl DiscoveredCycle {
    /// Exact cycle ratio (`None` represents $+\infty$ when `cycle_cost_k == 0` and `cycle_cost_k1 > 0`).
    pub fn ratio(&self) -> Option<BigRational> {
        if self.cycle_cost_k == 0 {
            None
        } else {
            Some(BigRational::new(
                BigInt::from(self.cycle_cost_k1),
                BigInt::from(self.cycle_cost_k),
            ))
        }
    }

    /// Compares two discovered cycles by exact cycle ratio (higher is better; $\infty$ highest),
    /// breaking ties by larger $\Delta$ per cycle step.
    pub fn cmp_quality(&self, other: &Self) -> std::cmp::Ordering {
        let r_ord = match (self.ratio(), other.ratio()) {
            (None, None) => std::cmp::Ordering::Equal,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some(_), None) => std::cmp::Ordering::Less,
            (Some(a), Some(b)) => a.cmp(&b),
        };
        r_ord.then_with(|| {
            let d_self = BigRational::new(
                BigInt::from(self.cycle_cost_k1 - self.cycle_cost_k),
                BigInt::from(self.cycle.len().max(1)),
            );
            let d_other = BigRational::new(
                BigInt::from(other.cycle_cost_k1 - other.cycle_cost_k),
                BigInt::from(other.cycle.len().max(1)),
            );
            d_self.cmp(&d_other)
        })
    }
}

/// Stage 2A: Algorithmically builds the reachable joint canonical state graph $G = (V, E)$ via BFS
/// (seeded with the witness's own trajectory so deep witness states are always reachable) and
/// extracts the **maximum-ratio positive-$\Delta$ cycle** using exact-integer Bellman-Ford and
/// exact-rational binary search.
pub fn discover_best_cycle(
    hit: &SearchHit,
    max_states: usize,
) -> Result<Option<DiscoveredCycle>, String> {
    if hit.algorithm == AlgorithmKind::Harmonic {
        return Ok(None);
    }

    let n = hit.metric.num_vertices();
    let cap = match hit.algorithm {
        AlgorithmKind::Wfa => max_states.min(450),
        _ => max_states,
    };

    let init_k = DeterministicAlgo::new(
        hit.algorithm,
        &hit.metric,
        &hit.init.initial_k,
        hit.init.mode,
    )?;
    let init_k1 = DeterministicAlgo::new(
        hit.algorithm,
        &hit.metric,
        &hit.init.initial_k1,
        hit.init.mode,
    )?;

    let start_key = (init_k.canonical_state(), init_k1.canonical_state());
    let mut key_to_id: HashMap<(AlgoStateKey, AlgoStateKey), usize> = HashMap::new();
    let mut nodes: Vec<(DeterministicAlgo, DeterministicAlgo)> = Vec::new();
    let mut adj: Vec<Vec<(usize, VertexId, Distance, Distance)>> = Vec::new();

    key_to_id.insert(start_key, 0);
    nodes.push((init_k.clone(), init_k1.clone()));
    adj.push(Vec::new());

    let mut queue: VecDeque<usize> = VecDeque::new();
    queue.push_back(0);

    // First trace the witness's own sequence into the graph so its post-divergence region is
    // guaranteed to be inside the BFS budget.
    {
        let mut cur_id = 0usize;
        let mut ak = init_k;
        let mut ak1 = init_k1;
        for &req in &hit.sequence {
            let ck = ak.serve(&hit.metric, req);
            let ck1 = ak1.serve(&hit.metric, req);
            let next_key = (ak.canonical_state(), ak1.canonical_state());
            let next_id = if let Some(&id) = key_to_id.get(&next_key) {
                id
            } else if nodes.len() < cap {
                let id = nodes.len();
                key_to_id.insert(next_key, id);
                nodes.push((ak.clone(), ak1.clone()));
                adj.push(Vec::new());
                queue.push_back(id);
                id
            } else {
                break;
            };
            if !adj[cur_id].iter().any(|&(_, r, _, _)| r == req) {
                adj[cur_id].push((next_id, req, ck, ck1));
            }
            cur_id = next_id;
        }
    }

    // Standard BFS expansion up to `cap` joint canonical states.
    while let Some(u) = queue.pop_front() {
        let (ak_base, ak1_base) = nodes[u].clone();
        for req in 0..n {
            if adj[u].iter().any(|&(_, r, _, _)| r == req) {
                continue;
            }
            let mut ak = ak_base.clone();
            let mut ak1 = ak1_base.clone();
            let ck = ak.serve(&hit.metric, req);
            let ck1 = ak1.serve(&hit.metric, req);
            let next_key = (ak.canonical_state(), ak1.canonical_state());
            let next_id = if let Some(&id) = key_to_id.get(&next_key) {
                id
            } else if nodes.len() < cap {
                let id = nodes.len();
                key_to_id.insert(next_key, id);
                nodes.push((ak, ak1));
                adj.push(Vec::new());
                queue.push_back(id);
                id
            } else {
                continue;
            };
            adj[u].push((next_id, req, ck, ck1));
        }
    }

    // 1. Check for an infinite-ratio cycle (sum(c_k) == 0, sum(c_{k+1}) > 0) using Bellman-Ford
    //    restricted to edges with c_k == 0 and weight -c_{k+1}.
    let best_raw_cycle = if let Some(inf_cyc) = find_negative_cycle(&adj, true, 0, 1) {
        inf_cyc
    } else {
        // 2. Check if any cycle with ratio > 1 exists (weight = 1*c_k - 1*c_{k+1} < 0).
        let Some(mut best_cyc) = find_negative_cycle(&adj, false, 1, 1) else {
            return Ok(None);
        };

        // Exact-rational binary search on cycle ratio R = p / q > 1.
        let (mut lo_num, mut lo_den) = cycle_ratio_pair(&best_cyc);
        let mut hi_num: i128 = (lo_num / lo_den.max(1) + 2).max(4);
        let mut hi_den: i128 = 1;
        // Double upper bound if needed (bounded by max step cost ratio).
        while hi_num < 1_000_000 {
            if let Some(c) = find_negative_cycle(&adj, false, hi_num, hi_den) {
                best_cyc = c;
                let (rn, rd) = cycle_ratio_pair(&best_cyc);
                lo_num = rn;
                lo_den = rd;
                hi_num *= 2;
            } else {
                break;
            }
        }

        for _ in 0..18 {
            // Exact mediant / midpoint rational: (lo_num * hi_den + hi_num * lo_den) / (2 * lo_den * hi_den)
            let mid_num = lo_num * hi_den + hi_num * lo_den;
            let mid_den = 2 * lo_den * hi_den;
            let g = gcd_i128(mid_num, mid_den);
            let (mn, md) = (mid_num / g, mid_den / g);
            if mn > 1_000_000_000_000 || md > 1_000_000_000_000 {
                break;
            }
            if let Some(c) = find_negative_cycle(&adj, false, mn, md) {
                best_cyc = c;
                let (rn, rd) = cycle_ratio_pair(&best_cyc);
                lo_num = rn;
                lo_den = rd;
            } else {
                hi_num = mn;
                hi_den = md;
            }
        }
        best_cyc
    };

    // Find shortest prefix from start node 0 to ANY vertex on `best_raw_cycle`, and rotate the
    // cycle to begin at that entry vertex.
    let cycle_nodes: HashMap<usize, usize> = best_raw_cycle
        .iter()
        .enumerate()
        .map(|(idx, &(u, _, _, _))| (u, idx))
        .collect();

    let mut parent: Vec<Option<(usize, VertexId)>> = vec![None; adj.len()];
    let mut visited = vec![false; adj.len()];
    let mut bfs = VecDeque::new();
    visited[0] = true;
    bfs.push_back(0usize);

    let mut entry_node = None;
    while let Some(u) = bfs.pop_front() {
        if cycle_nodes.contains_key(&u) {
            entry_node = Some(u);
            break;
        }
        for &(v, req, _, _) in &adj[u] {
            if !visited[v] {
                visited[v] = true;
                parent[v] = Some((u, req));
                bfs.push_back(v);
            }
        }
    }

    let Some(entry) = entry_node else {
        return Ok(None);
    };

    let mut prefix = Vec::new();
    let mut cur = entry;
    while let Some((p, req)) = parent[cur] {
        prefix.push(req);
        cur = p;
    }
    prefix.reverse();

    let rot = cycle_nodes[&entry];
    let mut cycle = Vec::with_capacity(best_raw_cycle.len());
    let mut cycle_cost_k: Distance = 0;
    let mut cycle_cost_k1: Distance = 0;
    for offset in 0..best_raw_cycle.len() {
        let (_, req, ck, ck1) = best_raw_cycle[(rot + offset) % best_raw_cycle.len()];
        cycle.push(req);
        cycle_cost_k += ck;
        cycle_cost_k1 += ck1;
    }

    Ok(Some(DiscoveredCycle {
        prefix,
        cycle,
        cycle_cost_k,
        cycle_cost_k1,
    }))
}

/// Bellman-Ford negative-cycle detector in exact `i128` arithmetic.
///
/// - When `zero_k_only == true`, only traverses edges with `ck == 0` with weight `-ck1`
///   (detecting $\rho = \infty$ cycles).
/// - Otherwise traverses all edges with weight `r_num * ck - r_den * ck1` (detecting cycles with
///   ratio strictly exceeding `r_num / r_den`).
fn find_negative_cycle(
    adj: &[Vec<(usize, VertexId, Distance, Distance)>],
    zero_k_only: bool,
    r_num: i128,
    r_den: i128,
) -> Option<Vec<(usize, VertexId, Distance, Distance)>> {
    let v_count = adj.len();
    if v_count == 0 {
        return None;
    }
    let mut dist = vec![0i128; v_count];
    let mut parent: Vec<Option<(usize, VertexId, Distance, Distance)>> = vec![None; v_count];
    let mut last_updated = None;

    for iter in 0..v_count {
        let mut any = false;
        for (u, edges) in adj.iter().enumerate() {
            let du = dist[u];
            for &(v, req, ck, ck1) in edges {
                if zero_k_only && ck != 0 {
                    continue;
                }
                let w = if zero_k_only {
                    -(ck1 as i128)
                } else {
                    r_num * (ck as i128) - r_den * (ck1 as i128)
                };
                let cand = du + w;
                if cand < dist[v] {
                    dist[v] = cand;
                    parent[v] = Some((u, req, ck, ck1));
                    any = true;
                    if iter == v_count - 1 {
                        last_updated = Some(v);
                    }
                }
            }
        }
        if !any {
            return None;
        }
    }

    let mut curr = last_updated?;
    // Walk back V steps to guarantee landing inside the negative cycle.
    for _ in 0..v_count {
        curr = parent[curr]?.0;
    }

    let start = curr;
    let mut cyc = Vec::new();
    loop {
        let (u, req, ck, ck1) = parent[curr]?;
        cyc.push((u, req, ck, ck1));
        curr = u;
        if curr == start {
            break;
        }
        if cyc.len() > v_count {
            return None;
        }
    }
    cyc.reverse();

    // Verify strict positive delta and strict negative total weight.
    let total_w: i128 = cyc
        .iter()
        .map(|&(_, _, ck, ck1)| {
            if zero_k_only {
                -(ck1 as i128)
            } else {
                r_num * (ck as i128) - r_den * (ck1 as i128)
            }
        })
        .sum();
    if total_w >= 0 {
        return None;
    }
    Some(cyc)
}

fn cycle_ratio_pair(cyc: &[(usize, VertexId, Distance, Distance)]) -> (i128, i128) {
    let sk: i128 = cyc.iter().map(|&(_, _, ck, _)| ck as i128).sum();
    let sk1: i128 = cyc.iter().map(|&(_, _, _, ck1)| ck1 as i128).sum();
    let g = gcd_i128(sk1, sk.max(1));
    (sk1 / g, sk.max(1) / g)
}

fn gcd_i128(mut a: i128, mut b: i128) -> i128 {
    a = a.abs();
    b = b.abs();
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.max(1)
}

/// Extends a `SearchHit` using a discovered positive-$\Delta$ cycle (`prefix + cycle^R`), choosing
/// `R` to show multiple full repetitions within `max_extended_len` and ensuring enough repetitions
/// to overcome any negative prefix $\Delta$ so the extended witness is strictly anomalous.
pub fn extend_hit_with_cycle(
    hit: &SearchHit,
    cyc: &DiscoveredCycle,
    target_reps: usize,
    max_extended_len: usize,
) -> Result<SearchHit, String> {
    let min_reps = target_reps.max(2);
    let cyc_len = cyc.cycle.len().max(1);
    let avail = max_extended_len.saturating_sub(cyc.prefix.len());
    let mut reps = (avail / cyc_len).clamp(2, min_reps);

    let mut seq = cyc.prefix.clone();
    for _ in 0..reps {
        seq.extend_from_slice(&cyc.cycle);
    }
    let mut res = evaluate_hit(hit.algorithm, hit.metric.clone(), hit.init.clone(), seq)?;
    // If prefix incurred negative delta, add cycle repetitions until total delta > 0.
    while !res.eval.is_anomaly() && reps < 64 {
        reps += 1;
        res.sequence.extend_from_slice(&cyc.cycle);
        res = evaluate_hit(
            hit.algorithm,
            hit.metric.clone(),
            hit.init.clone(),
            res.sequence,
        )?;
    }
    Ok(res)
}

/// Stage 2B: Greedy $\Delta$-horizon extension for randomized / non-cyclic witnesses (e.g.,
/// `harmonic`), repeatedly appending the request $r \in M$ that maximizes exact positive step
/// $\delta_t = \mathbb{E}[c_{k+1}] - \mathbb{E}[c_k] > 0$ until peak $\Delta$ is reached.
pub fn extend_horizon_greedy(hit: &SearchHit, max_len: usize) -> Result<SearchHit, String> {
    let n = hit.metric.num_vertices();
    let mut seq = hit.sequence.clone();

    if hit.algorithm == AlgorithmKind::Harmonic {
        let mut ak = HarmonicAlgo::new(&hit.init.initial_k);
        let mut ak1 = HarmonicAlgo::new(&hit.init.initial_k1);
        for &req in &seq {
            ak.serve(&hit.metric, req);
            ak1.serve(&hit.metric, req);
        }
        while seq.len() < max_len {
            let mut best_req = None;
            let mut best_delta = BigRational::zero();
            for req in 0..n {
                if seq.last() == Some(&req) {
                    continue;
                }
                let mut tk = ak.clone();
                let mut tk1 = ak1.clone();
                let ck = tk.serve(&hit.metric, req);
                let ck1 = tk1.serve(&hit.metric, req);
                let step_delta = ck1 - ck;
                if step_delta.is_positive() && step_delta > best_delta {
                    best_delta = step_delta;
                    best_req = Some(req);
                }
            }
            let Some(req) = best_req else {
                break;
            };
            ak.serve(&hit.metric, req);
            ak1.serve(&hit.metric, req);
            seq.push(req);
        }
    } else {
        let mut ak = DeterministicAlgo::new(
            hit.algorithm,
            &hit.metric,
            &hit.init.initial_k,
            hit.init.mode,
        )?;
        let mut ak1 = DeterministicAlgo::new(
            hit.algorithm,
            &hit.metric,
            &hit.init.initial_k1,
            hit.init.mode,
        )?;
        for &req in &seq {
            ak.serve(&hit.metric, req);
            ak1.serve(&hit.metric, req);
        }
        while seq.len() < max_len {
            let mut best_req = None;
            let mut best_delta: Distance = 0;
            for req in 0..n {
                if seq.last() == Some(&req) {
                    continue;
                }
                let mut tk = ak.clone();
                let mut tk1 = ak1.clone();
                let ck = tk.serve(&hit.metric, req);
                let ck1 = tk1.serve(&hit.metric, req);
                let step_delta = ck1 - ck;
                if step_delta > best_delta {
                    best_delta = step_delta;
                    best_req = Some(req);
                }
            }
            let Some(req) = best_req else {
                break;
            };
            ak.serve(&hit.metric, req);
            ak1.serve(&hit.metric, req);
            seq.push(req);
        }
    }

    evaluate_hit(hit.algorithm, hit.metric.clone(), hit.init.clone(), seq)
}

/// Runs the full algorithmic Phase B pipeline over a slice of Phase A witnesses:
/// - **Track 1 (Ratio Maximization):** For each `(algorithm, metric_family)` present in Phase A,
///   takes the top-ratio Phase A witness and runs `optimize_witness_ratio`.
/// - **Track 2 (Continuous Exploitation / Extension):** For each `(algorithm, metric_family)`
///   present in Phase A, searches all of its Phase A witnesses (plus its Stage 1 optimized witness)
///   for the highest-ratio positive-$\Delta$ cycle via `discover_best_cycle` and extends it; if no
///   cycle exists for that pair, runs `extend_horizon_greedy` on its best ratio-maximized witness.
///   Grouping per `(algorithm, metric_family)` ensures a cycle discovered in one metric family
///   (e.g., `tree` or `general`) never shadows cycle discovery in another (e.g., `line`).
///
/// Zero metrics, initial configs, or request sequences are hardcoded.
pub fn run_phase_b_generalizer(
    phase_a_witnesses: &[Witness],
    cfg: &PhaseBConfig,
) -> Result<Vec<Witness>, String> {
    if phase_a_witnesses.is_empty() {
        return Err("no Phase A witnesses found; run `explore` first".to_string());
    }

    // Reconstruct all Phase A hits.
    let mut all_hits: Vec<(String, String, SearchHit)> =
        Vec::with_capacity(phase_a_witnesses.len());
    for w in phase_a_witnesses {
        let hit = witness_to_hit(w)?;
        all_hits.push((w.id.clone(), w.metric.kind.clone(), hit));
    }

    // Group Phase A hits by (algorithm, metric_family) -> pick top-ratio witness as Track 1 seed.
    let mut best_by_pair: BTreeMap<(AlgorithmKind, String), (String, SearchHit)> = BTreeMap::new();
    for (id, fam, hit) in &all_hits {
        let key = (hit.algorithm, fam.clone());
        let replace = match best_by_pair.get(&key) {
            None => true,
            Some((_, prev)) => is_strictly_better_ratio(&hit.eval, &prev.eval),
        };
        if replace {
            best_by_pair.insert(key, (id.clone(), hit.clone()));
        }
    }

    // --- Track 1: Parallel ratio maximization per (algorithm, metric_family) ---
    let pair_entries: Vec<((AlgorithmKind, String), (String, SearchHit))> =
        best_by_pair.into_iter().collect();
    let track1_results: Result<Vec<(AlgorithmKind, String, SearchHit, Witness)>, String> =
        pair_entries
            .into_par_iter()
            .enumerate()
            .map(|(idx, ((algo, fam), (_orig_id, seed_hit)))| {
                let local_seed = cfg.seed.wrapping_add((idx as u64 + 1).wrapping_mul(10007));
                let opt_hit = optimize_witness_ratio(&seed_hit, cfg, local_seed)?;
                let out_id = format!(
                    "phaseb_{}_{}_k{}_max_ratio",
                    algo.as_str().replace('-', "_"),
                    fam,
                    opt_hit.init.k
                );
                let witness = hit_to_witness(out_id, &opt_hit, cfg.seed)?;
                Ok((algo, fam, opt_hit, witness))
            })
            .collect();
    let track1_results = track1_results?;

    let mut out_witnesses: Vec<Witness> = track1_results
        .iter()
        .map(|(_, _, _, w)| w.clone())
        .collect();

    // --- Track 2: Algorithmic cycle discovery & continuous exploitation per (algorithm, metric_family) ---
    // Gather candidate hits per (algorithm, metric_family) (all Phase A hits + Stage 1 optimized hits)
    // so that a cycle in one metric family (e.g. `tree`) cannot shadow another (e.g. `line`).
    let mut cands_by_pair: BTreeMap<(AlgorithmKind, String), Vec<SearchHit>> = BTreeMap::new();
    for (_, fam, opt_hit, _) in &track1_results {
        cands_by_pair
            .entry((opt_hit.algorithm, fam.clone()))
            .or_default()
            .push(opt_hit.clone());
    }
    for (_, fam, hit) in &all_hits {
        cands_by_pair
            .entry((hit.algorithm, fam.clone()))
            .or_default()
            .push(hit.clone());
    }

    let pair_candidates: Vec<((AlgorithmKind, String), Vec<SearchHit>)> =
        cands_by_pair.into_iter().collect();

    let track2_results: Result<Vec<Option<Witness>>, String> = pair_candidates
        .into_par_iter()
        .map(|((algo, fam), candidates)| {
            // Search all candidates for this (algorithm, metric_family) for the highest-ratio positive-delta cycle.
            let mut best_cycle_match: Option<(SearchHit, DiscoveredCycle)> = None;
            for hit in &candidates {
                if let Some(cyc) = discover_best_cycle(hit, cfg.max_cycle_states)? {
                    let replace = match &best_cycle_match {
                        None => true,
                        Some((_, prev)) => cyc.cmp_quality(prev) == std::cmp::Ordering::Greater,
                    };
                    if replace {
                        best_cycle_match = Some((hit.clone(), cyc));
                    }
                }
            }

            if let Some((base_hit, cyc)) = best_cycle_match {
                let extended =
                    extend_hit_with_cycle(&base_hit, &cyc, cfg.cycle_reps, cfg.max_extended_len)?;
                if extended.eval.is_anomaly() {
                    // Also run metric weight amplification on the extended cyclic witness to
                    // maximize its ratio, keeping the amplified metric only if it preserves the
                    // positive-delta cycle.
                    let mut amp_cfg = cfg.clone();
                    amp_cfg.sa_iterations = 0; // Preserve exact cyclic sequence, only scale metric weights.
                    let amplified = optimize_witness_ratio(&extended, &amp_cfg, cfg.seed)?;
                    let chosen = if detect_cycle(&amplified)? {
                        amplified
                    } else {
                        extended
                    };
                    let out_id = format!(
                        "phaseb_{}_{}_k{}_cycle_ext",
                        algo.as_str().replace('-', "_"),
                        fam,
                        chosen.init.k
                    );
                    let w = hit_to_witness(out_id, &chosen, cfg.seed)?;
                    return Ok(Some(w));
                }
            }

            // No finite cycle discovered -> greedy delta-horizon extension on best ratio candidate.
            if let Some(best_hit) = candidates.into_iter().max_by(|a, b| {
                if is_strictly_better_ratio(&a.eval, &b.eval) {
                    std::cmp::Ordering::Greater
                } else if is_strictly_better_ratio(&b.eval, &a.eval) {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            }) {
                let horizon_cap = if algo == AlgorithmKind::Harmonic {
                    12
                } else {
                    cfg.max_extended_len
                };
                let extended = extend_horizon_greedy(&best_hit, horizon_cap)?;
                if extended.sequence.len() > best_hit.sequence.len() && extended.eval.is_anomaly() {
                    let out_id = format!(
                        "phaseb_{}_{}_k{}_horizon_ext",
                        algo.as_str().replace('-', "_"),
                        fam,
                        extended.init.k
                    );
                    let w = hit_to_witness(out_id, &extended, cfg.seed)?;
                    return Ok(Some(w));
                }
            }

            Ok(None)
        })
        .collect();

    for w in track2_results?.into_iter().flatten() {
        out_witnesses.push(w);
    }

    out_witnesses.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out_witnesses)
}
