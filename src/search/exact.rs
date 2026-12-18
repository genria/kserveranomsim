//! Tier 1 exact exhaustive / BFS search with sound delta-dominance pruning.
//!
//! For any deterministic algorithm with canonical state `J = (state_k, state_k1)`,
//! if two request prefixes reach the same joint state `J` and the earlier (or
//! equal-length) prefix has `delta = cost_{k+1} - cost_k` greater than or equal to
//! the new prefix, then every suffix producing an anomaly from the new prefix also
//! produces an anomaly of no greater length from the earlier prefix. Therefore
//! dominance pruning by `best_delta[J]` is 100% sound for anomaly detection.

use std::collections::HashMap;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{Signed, Zero};
use rayon::prelude::*;

use crate::algo::{
    AlgoStateKey, AlgorithmKind, DeterministicAlgo, ExactEvaluation, HarmonicAlgo,
    InitialConfigPair, KServerAlgo,
};
use crate::metric::{Distance, Metric, MetricSpace, VertexId};
use crate::search::{NearMiss, SearchHit, SearchOutcome};

/// Configuration for Tier 1 exact BFS search.
#[derive(Debug, Clone)]
pub struct ExactSearchConfig {
    /// Maximum request sequence length `L`.
    pub max_len: usize,
    /// Stop expanding deeper levels once an anomaly has been found (after completing
    /// the current level so the best ratio at the shortest anomaly length is chosen).
    pub stop_at_first_anomaly_len: bool,
    /// Optional safety cap on frontier states per level for large-state algorithms.
    pub max_frontier_per_level: usize,
    /// Number of near-miss sequences to retain when no anomaly is found.
    pub top_near_misses: usize,
}

impl Default for ExactSearchConfig {
    fn default() -> Self {
        Self {
            max_len: 12,
            stop_at_first_anomaly_len: true,
            max_frontier_per_level: 250_000,
            top_near_misses: 10,
        }
    }
}

#[derive(Clone)]
struct BfsNode {
    algo_k: DeterministicAlgo,
    algo_k1: DeterministicAlgo,
    cost_k: Distance,
    cost_k1: Distance,
    sequence: Vec<VertexId>,
}

/// Runs Tier 1 exact BFS search for any v1 algorithm (deterministic or exact-DP Harmonic).
pub fn exact_bfs_search(
    kind: AlgorithmKind,
    metric: &MetricSpace,
    init: &InitialConfigPair,
    config: &ExactSearchConfig,
) -> Result<SearchOutcome, String> {
    if kind == AlgorithmKind::Harmonic {
        return Ok(exact_bfs_harmonic(metric, init, config));
    }

    let n = metric.num_vertices();
    let diameter = metric.diameter();

    let start_k = DeterministicAlgo::new(kind, metric, &init.initial_k, init.mode)?;
    let start_k1 = DeterministicAlgo::new(kind, metric, &init.initial_k1, init.mode)?;

    let mut best_delta: HashMap<(AlgoStateKey, AlgoStateKey), Distance> = HashMap::new();
    let start_key = (start_k.canonical_state(), start_k1.canonical_state());
    best_delta.insert(start_key, 0);

    let mut frontier = vec![BfsNode {
        algo_k: start_k,
        algo_k1: start_k1,
        cost_k: 0,
        cost_k1: 0,
        sequence: Vec::new(),
    }];

    let mut best_anomaly: Option<SearchHit> = None;
    let mut near_misses: Vec<NearMiss> = Vec::new();
    let mut states_evaluated: u64 = 0;

    let is_uniform = matches!(metric, MetricSpace::Uniform(_));

    for depth in 1..=config.max_len {
        if frontier.is_empty() {
            break;
        }

        // Expand current frontier in parallel across CPU cores.
        let expanded: Vec<(BfsNode, (AlgoStateKey, AlgoStateKey))> = frontier
            .par_iter()
            .flat_map_iter(|node| {
                let last_req = node.sequence.last().copied();
                let mut seen_uncovered_at_d1 = false;
                let mut children = Vec::with_capacity(n);

                for req in 0..n {
                    // Skipping consecutive duplicate requests r_t == r_{t-1} is a proven no-op
                    // for every lazy algorithm in v1 (including LRU, LazyDC, and WFA).
                    if last_req == Some(req) {
                        continue;
                    }
                    if depth == 1 && is_uniform {
                        let in_k = init.initial_k.contains(&req);
                        let in_k1 = init.initial_k1.contains(&req);
                        if !in_k && !in_k1 {
                            if seen_uncovered_at_d1 {
                                continue;
                            }
                            seen_uncovered_at_d1 = true;
                        }
                    }

                    let mut next_k = node.algo_k.clone();
                    let mut next_k1 = node.algo_k1.clone();
                    let sc_k = next_k.serve(metric, req);
                    let sc_k1 = next_k1.serve(metric, req);

                    let mut seq = Vec::with_capacity(depth);
                    seq.extend_from_slice(&node.sequence);
                    seq.push(req);

                    let key = (next_k.canonical_state(), next_k1.canonical_state());
                    children.push((
                        BfsNode {
                            algo_k: next_k,
                            algo_k1: next_k1,
                            cost_k: node.cost_k + sc_k,
                            cost_k1: node.cost_k1 + sc_k1,
                            sequence: seq,
                        },
                        key,
                    ));
                }
                children
            })
            .collect();

        states_evaluated += expanded.len() as u64;

        let mut next_frontier: Vec<BfsNode> = Vec::new();
        let mut level_best: HashMap<(AlgoStateKey, AlgoStateKey), usize> = HashMap::new();

        for (child, key) in expanded {
            let delta = child.cost_k1 - child.cost_k;

            if delta > 0 {
                let eval = ExactEvaluation::from_costs(
                    BigRational::from_integer(BigInt::from(child.cost_k)),
                    BigRational::from_integer(BigInt::from(child.cost_k1)),
                    depth,
                    diameter,
                );
                let replace = match &best_anomaly {
                    None => true,
                    Some(prev) => {
                        eval.cmp_ratio(&prev.eval) == std::cmp::Ordering::Greater
                            || (eval.cmp_ratio(&prev.eval) == std::cmp::Ordering::Equal
                                && child.sequence.len() < prev.sequence.len())
                    }
                };
                if replace {
                    best_anomaly = Some(SearchHit {
                        algorithm: kind,
                        metric: metric.clone(),
                        init: init.clone(),
                        sequence: child.sequence.clone(),
                        eval,
                    });
                }
            } else if child.cost_k > 0 && config.top_near_misses > 0 {
                let eval = ExactEvaluation::from_costs(
                    BigRational::from_integer(BigInt::from(child.cost_k)),
                    BigRational::from_integer(BigInt::from(child.cost_k1)),
                    depth,
                    diameter,
                );
                insert_near_miss(
                    &mut near_misses,
                    NearMiss {
                        algorithm: kind,
                        metric_label: metric.label(),
                        k: init.k,
                        init_mode: init.mode,
                        initial_k: init.initial_k.clone(),
                        initial_k1: init.initial_k1.clone(),
                        sequence: child.sequence.clone(),
                        eval,
                    },
                    config.top_near_misses,
                );
            }

            // Dominance check: skip if an equal-or-shorter sequence already reached `key`
            // with delta >= current delta.
            if let Some(&prev_delta) = best_delta.get(&key)
                && delta <= prev_delta
            {
                continue;
            }
            best_delta.insert(key.clone(), delta);

            if let Some(&idx) = level_best.get(&key) {
                next_frontier[idx] = child;
            } else {
                let idx = next_frontier.len();
                level_best.insert(key, idx);
                next_frontier.push(child);
            }
        }

        if best_anomaly.is_some() && config.stop_at_first_anomaly_len {
            break;
        }

        // If frontier exceeds safety cap, prioritize nodes closest to anomaly (largest delta).
        if next_frontier.len() > config.max_frontier_per_level {
            next_frontier.sort_by_key(|a| std::cmp::Reverse(a.cost_k1 - a.cost_k));
            next_frontier.truncate(config.max_frontier_per_level);
        }

        frontier = next_frontier;
    }

    Ok(SearchOutcome {
        best_anomaly,
        near_misses,
        states_evaluated,
    })
}

#[derive(Clone)]
struct HarmonicBfsNode {
    algo_k: HarmonicAlgo,
    algo_k1: HarmonicAlgo,
    cost_k: BigRational,
    cost_k1: BigRational,
    sequence: Vec<VertexId>,
}

/// Tier 1 exact BFS search for Lazy Harmonic using exact `BigRational` expected-cost DP.
fn exact_bfs_harmonic(
    metric: &MetricSpace,
    init: &InitialConfigPair,
    config: &ExactSearchConfig,
) -> SearchOutcome {
    let n = metric.num_vertices();
    let diameter = metric.diameter();
    let is_uniform = matches!(metric, MetricSpace::Uniform(_));

    let mut frontier = vec![HarmonicBfsNode {
        algo_k: HarmonicAlgo::new(&init.initial_k),
        algo_k1: HarmonicAlgo::new(&init.initial_k1),
        cost_k: BigRational::zero(),
        cost_k1: BigRational::zero(),
        sequence: Vec::new(),
    }];

    let mut best_anomaly: Option<SearchHit> = None;
    let mut near_misses: Vec<NearMiss> = Vec::new();
    let mut states_evaluated: u64 = 0;

    for depth in 1..=config.max_len {
        if frontier.is_empty() {
            break;
        }

        let expanded: Vec<HarmonicBfsNode> = frontier
            .par_iter()
            .flat_map_iter(|node| {
                let last_req = node.sequence.last().copied();
                let mut seen_uncovered_at_d1 = false;
                let mut children = Vec::with_capacity(n);

                for req in 0..n {
                    if last_req == Some(req) {
                        continue;
                    }
                    if depth == 1 && is_uniform {
                        let in_k = init.initial_k.contains(&req);
                        let in_k1 = init.initial_k1.contains(&req);
                        if !in_k && !in_k1 {
                            if seen_uncovered_at_d1 {
                                continue;
                            }
                            seen_uncovered_at_d1 = true;
                        }
                    }

                    let mut next_k = node.algo_k.clone();
                    let mut next_k1 = node.algo_k1.clone();
                    let sc_k = next_k.serve(metric, req);
                    let sc_k1 = next_k1.serve(metric, req);

                    let mut seq = Vec::with_capacity(depth);
                    seq.extend_from_slice(&node.sequence);
                    seq.push(req);

                    children.push(HarmonicBfsNode {
                        algo_k: next_k,
                        algo_k1: next_k1,
                        cost_k: &node.cost_k + &sc_k,
                        cost_k1: &node.cost_k1 + &sc_k1,
                        sequence: seq,
                    });
                }
                children
            })
            .collect();

        states_evaluated += expanded.len() as u64;

        let mut next_frontier = Vec::with_capacity(expanded.len());
        for child in expanded {
            let delta = &child.cost_k1 - &child.cost_k;
            if delta.is_positive() {
                let eval = ExactEvaluation::from_costs(
                    child.cost_k.clone(),
                    child.cost_k1.clone(),
                    depth,
                    diameter,
                );
                let replace = match &best_anomaly {
                    None => true,
                    Some(prev) => {
                        eval.cmp_ratio(&prev.eval) == std::cmp::Ordering::Greater
                            || (eval.cmp_ratio(&prev.eval) == std::cmp::Ordering::Equal
                                && child.sequence.len() < prev.sequence.len())
                    }
                };
                if replace {
                    best_anomaly = Some(SearchHit {
                        algorithm: AlgorithmKind::Harmonic,
                        metric: metric.clone(),
                        init: init.clone(),
                        sequence: child.sequence.clone(),
                        eval,
                    });
                }
            } else if child.cost_k.is_positive() && config.top_near_misses > 0 {
                let eval = ExactEvaluation::from_costs(
                    child.cost_k.clone(),
                    child.cost_k1.clone(),
                    depth,
                    diameter,
                );
                insert_near_miss(
                    &mut near_misses,
                    NearMiss {
                        algorithm: AlgorithmKind::Harmonic,
                        metric_label: metric.label(),
                        k: init.k,
                        init_mode: init.mode,
                        initial_k: init.initial_k.clone(),
                        initial_k1: init.initial_k1.clone(),
                        sequence: child.sequence.clone(),
                        eval,
                    },
                    config.top_near_misses,
                );
            }
            next_frontier.push(child);
        }

        if best_anomaly.is_some() && config.stop_at_first_anomaly_len {
            break;
        }

        if next_frontier.len() > config.max_frontier_per_level {
            next_frontier.sort_by_key(|a| std::cmp::Reverse(&a.cost_k1 - &a.cost_k));
            next_frontier.truncate(config.max_frontier_per_level);
        }
        frontier = next_frontier;
    }

    SearchOutcome {
        best_anomaly,
        near_misses,
        states_evaluated,
    }
}

/// Inserts a near-miss candidate while maintaining a deduplicated top-`limit` list
/// sorted descending by ratio `rho <= 1`.
pub fn insert_near_miss(list: &mut Vec<NearMiss>, candidate: NearMiss, limit: usize) {
    if limit == 0 {
        return;
    }
    if list.iter().any(|m| m.sequence == candidate.sequence) {
        return;
    }
    if list.len() == limit
        && let Some(worst) = list.last()
        && candidate.eval.cmp_ratio(&worst.eval) != std::cmp::Ordering::Greater
    {
        return;
    }
    list.push(candidate);
    list.sort_by(|a, b| {
        b.eval
            .cmp_ratio(&a.eval)
            .then_with(|| a.sequence.len().cmp(&b.sequence.len()))
    });
    if list.len() > limit {
        list.truncate(limit);
    }
}
