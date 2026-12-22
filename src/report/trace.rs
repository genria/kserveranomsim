//! Deterministic witness replay producing rich per-step visual traces for SVG rendering.
//!
//! Replays any canonical `Witness` (PLAN.md §6.3) using exact integer / rational arithmetic
//! to recover per-step server movements, algorithm-specific internal state (Lazy DC virtual
//! coordinates, Balance($\alpha$) cumulative costs & scores, WFA candidate scores, FIFO/LRU
//! cache slot queues, Harmonic exact probability distributions), and anomaly-origin / cycle
//! markers without altering the canonical JSON witness schema.

use std::collections::{BTreeSet, HashMap};

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{Signed, Zero};

use crate::algo::{
    AlgoStateKey, AlgorithmKind, DeterministicAlgo, ExactEvaluation, HarmonicAlgo, InitMode,
    KServerAlgo,
};
use crate::metric::{Distance, Metric, MetricSpace, Rational, TreePoint, VertexId};
use crate::search::{Witness, WitnessMetrics};

/// Paging action taken during a single FIFO / LRU step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PagingAction {
    /// Initial state at `t = 0`.
    Init,
    /// Requested page was already in an occupied cache slot.
    Hit,
    /// Miss filled an initially empty slot (colocated warm-up).
    FillEmpty { slot: usize },
    /// Miss evicted the oldest / least-recently-used slot.
    Evict {
        slot: usize,
        evicted_vertex: VertexId,
    },
}

/// Algorithm-specific internal state captured for a single deterministic snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlgoStepAnnotation {
    Greedy {
        /// Distances `d(s_i, r_t)` for each server before the move (empty on `t = 0` or hit).
        distances: Vec<Distance>,
        tied: bool,
    },
    Paging {
        /// Cache slots ordered from oldest (evict next) to newest, followed by empty slots:
        /// `(slot_idx, vertex, occupied)`.
        slots_ordered: Vec<(usize, VertexId, bool)>,
        action: PagingAction,
    },
    LazyDcLine {
        prev_virtual: Vec<Rational>,
        virtual_pos: Vec<Rational>,
        arrived_virtual: Option<usize>,
        tied: bool,
    },
    LazyDcTree {
        prev_virtual: Vec<TreePoint>,
        virtual_pos: Vec<TreePoint>,
        arrived_virtual: Option<usize>,
        tied: bool,
    },
    Balance {
        alpha: Rational,
        cum_costs: Vec<Distance>,
        /// Candidate scores `c_i + alpha * d(s_i, r_t)` before the move (empty on `t = 0` or hit).
        candidate_scores: Vec<Rational>,
        tied: bool,
    },
    Wfa {
        /// Candidate scores `w_{t-1}(S - s_i + r_t) + d(s_i, r_t)` before the move
        /// (empty on `t = 0` or hit).
        candidate_scores: Vec<Distance>,
        tied: bool,
    },
}

/// Single deterministic side (`k` or `k + 1`) snapshot at step `t`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetSnapshot {
    pub prev_servers: Vec<VertexId>,
    pub servers: Vec<VertexId>,
    pub moved_server: Option<usize>,
    pub moved_from: Option<VertexId>,
    pub is_hit: bool,
    pub step_cost: BigRational,
    pub cum_cost: BigRational,
    pub annotation: AlgoStepAnnotation,
}

/// Single randomized Harmonic side (`k` or `k + 1`) snapshot at step `t`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarmonicSnapshot {
    pub step_cost: BigRational,
    pub cum_cost: BigRational,
    /// Reachable sorted configurations sorted by descending probability, then lexicographically.
    pub distribution: Vec<(Vec<VertexId>, BigRational)>,
    /// Exact expected number of servers at each vertex `v in 0..n`.
    pub vertex_occupancy: Vec<BigRational>,
    /// Exact probability that vertex `v` is covered by at least one server.
    pub vertex_presence: Vec<BigRational>,
}

/// Snapshot for either a deterministic or randomized algorithm at step `t`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotState {
    Deterministic(DetSnapshot),
    Harmonic(HarmonicSnapshot),
}

impl SnapshotState {
    pub fn step_cost(&self) -> &BigRational {
        match self {
            Self::Deterministic(d) => &d.step_cost,
            Self::Harmonic(h) => &h.step_cost,
        }
    }

    pub fn cum_cost(&self) -> &BigRational {
        match self {
            Self::Deterministic(d) => &d.cum_cost,
            Self::Harmonic(h) => &h.cum_cost,
        }
    }
}

/// One aligned row (`t = 0` initial or `t = 1..=|sigma|`) comparing `k` vs. `k + 1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRow {
    pub step: usize,
    pub request: Option<VertexId>,
    pub side_k: SnapshotState,
    pub side_k1: SnapshotState,
    /// Exact step cost difference `step_cost_{k+1} - step_cost_k`.
    pub step_delta: BigRational,
    /// Exact cumulative difference `cum_{k+1}(t) - cum_k(t)`.
    pub cum_delta: BigRational,
    /// Whether this step is the first divergence between `k` and `k + 1`.
    pub is_first_diverge: bool,
    /// Whether `step_cost_{k+1} > step_cost_k`.
    pub is_penalty: bool,
    /// Whether `step_cost_{k+1} < step_cost_k`.
    pub is_advantage: bool,
    /// Whether this is the first step where cumulative `Delta(t) > 0`.
    pub is_anomaly_origin: bool,
}

/// Complete replayed visual trace for a `Witness`.
#[derive(Debug, Clone)]
pub struct VisualTrace {
    pub algorithm: AlgorithmKind,
    pub metric: MetricSpace,
    pub rows: Vec<StepRow>,
    pub first_diverge_step: Option<usize>,
    pub anomaly_origin_step: Option<usize>,
    /// `(start_step, end_step)` if a positive-Delta cycle closes within `0..=|sigma|`.
    pub in_seq_cycle: Option<(usize, usize)>,
    /// `true` if `witness.cycle_detected` is true but the cycle closes upon repeating `sigma`.
    pub block_repeat_cycle: bool,
    /// `true` iff exact replay confirms a strict Belady-like anomaly (`cost_{k+1} > cost_k`).
    pub is_anomaly: bool,
}

/// Deterministically replays `witness` to build a verified `VisualTrace`.
pub fn replay_visual_trace(witness: &Witness) -> Result<VisualTrace, String> {
    let algorithm = AlgorithmKind::parse(&witness.algorithm)?;
    let metric = MetricSpace::from_spec(&witness.metric)
        .map_err(|e| format!("failed to reconstruct metric for '{}': {e}", witness.id))?;
    validate_witness_structure(witness, algorithm, &metric)?;

    let trace = if algorithm == AlgorithmKind::Harmonic {
        replay_harmonic(witness, algorithm, metric)?
    } else {
        replay_deterministic(witness, algorithm, metric)?
    };

    // Verify all serialized exact metrics match the exact replayed costs.
    if let Some(last) = trace.rows.last() {
        let eval = ExactEvaluation::from_costs(
            last.side_k.cum_cost().clone(),
            last.side_k1.cum_cost().clone(),
            witness.sequence.len(),
            trace.metric.diameter(),
        );
        let expected = WitnessMetrics::from(&eval);
        if expected != witness.metrics {
            return Err(format!(
                "replay metric mismatch for '{}': witness has (cost_k={}, cost_k1={}, ratio={}, delta={}, per_req={}, norm_diam={}), replayed ({}, {}, {}, {}, {}, {})",
                witness.id,
                witness.metrics.cost_k,
                witness.metrics.cost_k1,
                witness.metrics.ratio,
                witness.metrics.additive_diff,
                witness.metrics.per_request_diff,
                witness.metrics.normalized_diff,
                expected.cost_k,
                expected.cost_k1,
                expected.ratio,
                expected.additive_diff,
                expected.per_request_diff,
                expected.normalized_diff
            ));
        }
    }

    Ok(trace)
}

fn validate_witness_structure(
    witness: &Witness,
    algorithm: AlgorithmKind,
    metric: &MetricSpace,
) -> Result<(), String> {
    if !algorithm.supports_metric(metric) {
        return Err(format!(
            "witness '{}': algorithm '{}' is not applicable to metric kind '{}'",
            witness.id,
            algorithm.as_str(),
            metric.kind()
        ));
    }
    if witness.k == 0 {
        return Err(format!("witness '{}': k must be >= 1", witness.id));
    }
    if witness.initial_k.len() != witness.k {
        return Err(format!(
            "witness '{}': initial_k length {} != k ({})",
            witness.id,
            witness.initial_k.len(),
            witness.k
        ));
    }
    if witness.initial_k1.len() != witness.k + 1 {
        return Err(format!(
            "witness '{}': initial_k1 length {} != k + 1 ({})",
            witness.id,
            witness.initial_k1.len(),
            witness.k + 1
        ));
    }

    let n = metric.num_vertices();
    for &v in witness
        .initial_k
        .iter()
        .chain(witness.initial_k1.iter())
        .chain(witness.sequence.iter())
    {
        if v >= n {
            return Err(format!(
                "witness '{}': vertex id {v} out of bounds for |M| = {n}",
                witness.id
            ));
        }
    }

    match witness.init_mode {
        InitMode::Colocated => {
            let origin = witness.initial_k[0];
            if witness.initial_k.iter().any(|&v| v != origin)
                || witness.initial_k1.iter().any(|&v| v != origin)
            {
                return Err(format!(
                    "witness '{}': colocated init_mode requires all servers in initial_k and initial_k1 to start at the same origin vertex",
                    witness.id
                ));
            }
        }
        InitMode::DistinctNested => {
            let uniq_k: BTreeSet<VertexId> = witness.initial_k.iter().copied().collect();
            if uniq_k.len() != witness.k {
                return Err(format!(
                    "witness '{}': distinct_nested init_mode requires k distinct vertices in initial_k",
                    witness.id
                ));
            }
            if witness.initial_k1[..witness.k] != witness.initial_k[..]
                || uniq_k.contains(&witness.initial_k1[witness.k])
            {
                return Err(format!(
                    "witness '{}': distinct_nested init_mode requires initial_k1 = initial_k ++ [extra] with extra not in initial_k",
                    witness.id
                ));
            }
        }
    }

    Ok(())
}

fn replay_deterministic(
    witness: &Witness,
    algorithm: AlgorithmKind,
    metric: MetricSpace,
) -> Result<VisualTrace, String> {
    let mut algo_k =
        DeterministicAlgo::new(algorithm, &metric, &witness.initial_k, witness.init_mode)?;
    let mut algo_k1 =
        DeterministicAlgo::new(algorithm, &metric, &witness.initial_k1, witness.init_mode)?;

    let mut rows = Vec::with_capacity(witness.sequence.len() + 1);
    let init_k = build_init_det_snapshot(&algo_k);
    let init_k1 = build_init_det_snapshot(&algo_k1);
    rows.push(StepRow {
        step: 0,
        request: None,
        side_k: SnapshotState::Deterministic(init_k),
        side_k1: SnapshotState::Deterministic(init_k1),
        step_delta: BigRational::zero(),
        cum_delta: BigRational::zero(),
        is_first_diverge: false,
        is_penalty: false,
        is_advantage: false,
        is_anomaly_origin: false,
    });

    let mut seen_states: HashMap<(AlgoStateKey, AlgoStateKey), (usize, Distance)> = HashMap::new();
    seen_states.insert(
        (algo_k.canonical_state(), algo_k1.canonical_state()),
        (0, 0),
    );

    let mut cum_k: Distance = 0;
    let mut cum_k1: Distance = 0;
    let mut first_diverge_step: Option<usize> = None;
    let mut anomaly_origin_step: Option<usize> = None;
    let mut in_seq_cycle: Option<(usize, usize)> = None;

    for (idx, &req) in witness.sequence.iter().enumerate() {
        let step_num = idx + 1;
        let (snap_k, sc_k) = step_deterministic(&mut algo_k, &metric, req, cum_k);
        let (snap_k1, sc_k1) = step_deterministic(&mut algo_k1, &metric, req, cum_k1);
        cum_k += sc_k;
        cum_k1 += sc_k1;

        let step_delta_int = sc_k1 - sc_k;
        let cum_delta_int = cum_k1 - cum_k;
        let step_delta = BigRational::from_integer(BigInt::from(step_delta_int));
        let cum_delta = BigRational::from_integer(BigInt::from(cum_delta_int));

        let diverged_here = is_det_diverged(&snap_k, &snap_k1);
        let is_first_diverge = if first_diverge_step.is_none() && diverged_here {
            first_diverge_step = Some(step_num);
            true
        } else {
            false
        };

        let is_anomaly_origin = if anomaly_origin_step.is_none() && cum_delta_int > 0 {
            anomaly_origin_step = Some(step_num);
            true
        } else {
            false
        };

        if in_seq_cycle.is_none() {
            let key = (algo_k.canonical_state(), algo_k1.canonical_state());
            if let Some(&(prev_step, prev_delta)) = seen_states.get(&key) {
                if cum_delta_int > prev_delta {
                    in_seq_cycle = Some((prev_step, step_num));
                } else if cum_delta_int < prev_delta {
                    seen_states.insert(key, (step_num, cum_delta_int));
                }
            } else {
                seen_states.insert(key, (step_num, cum_delta_int));
            }
        }

        rows.push(StepRow {
            step: step_num,
            request: Some(req),
            side_k: SnapshotState::Deterministic(snap_k),
            side_k1: SnapshotState::Deterministic(snap_k1),
            step_delta,
            cum_delta,
            is_first_diverge,
            is_penalty: step_delta_int > 0,
            is_advantage: step_delta_int < 0,
            is_anomaly_origin,
        });
    }

    let block_repeat_cycle = witness.cycle_detected && in_seq_cycle.is_none();
    let is_anomaly = cum_k1 > cum_k;

    Ok(VisualTrace {
        algorithm,
        metric,
        rows,
        first_diverge_step,
        anomaly_origin_step,
        in_seq_cycle,
        block_repeat_cycle,
        is_anomaly,
    })
}

fn is_det_diverged(snap_k: &DetSnapshot, snap_k1: &DetSnapshot) -> bool {
    if snap_k.step_cost != snap_k1.step_cost || snap_k.moved_server != snap_k1.moved_server {
        return true;
    }
    let set_k: BTreeSet<VertexId> = snap_k.servers.iter().copied().collect();
    let set_k1: BTreeSet<VertexId> = snap_k1.servers.iter().copied().collect();
    if !set_k.is_subset(&set_k1) {
        return true;
    }
    if let (
        AlgoStepAnnotation::Paging { action: ak, .. },
        AlgoStepAnnotation::Paging { action: ak1, .. },
    ) = (&snap_k.annotation, &snap_k1.annotation)
        && ak != ak1
    {
        return true;
    }
    false
}

fn build_init_det_snapshot(algo: &DeterministicAlgo) -> DetSnapshot {
    let servers = algo.servers();
    let annotation = match algo {
        DeterministicAlgo::Greedy(_) => AlgoStepAnnotation::Greedy {
            distances: Vec::new(),
            tied: false,
        },
        DeterministicAlgo::Fifo(a) => AlgoStepAnnotation::Paging {
            slots_ordered: order_paging_slots(&a.slot_states()),
            action: PagingAction::Init,
        },
        DeterministicAlgo::Lru(a) => AlgoStepAnnotation::Paging {
            slots_ordered: order_paging_slots(&a.slot_states()),
            action: PagingAction::Init,
        },
        DeterministicAlgo::LazyDc(a) => {
            if let Some(v) = a.line_virtual_positions() {
                AlgoStepAnnotation::LazyDcLine {
                    prev_virtual: v.to_vec(),
                    virtual_pos: v.to_vec(),
                    arrived_virtual: None,
                    tied: false,
                }
            } else {
                let v = a.tree_virtual_positions().unwrap_or(&[]).to_vec();
                AlgoStepAnnotation::LazyDcTree {
                    prev_virtual: v.clone(),
                    virtual_pos: v,
                    arrived_virtual: None,
                    tied: false,
                }
            }
        }
        DeterministicAlgo::Balance(a) => AlgoStepAnnotation::Balance {
            alpha: a.alpha(),
            cum_costs: a.cumulative_costs().to_vec(),
            candidate_scores: Vec::new(),
            tied: false,
        },
        DeterministicAlgo::Wfa(_) => AlgoStepAnnotation::Wfa {
            candidate_scores: Vec::new(),
            tied: false,
        },
    };

    DetSnapshot {
        prev_servers: servers.clone(),
        servers,
        moved_server: None,
        moved_from: None,
        is_hit: false,
        step_cost: BigRational::zero(),
        cum_cost: BigRational::zero(),
        annotation,
    }
}

fn step_deterministic(
    algo: &mut DeterministicAlgo,
    metric: &MetricSpace,
    req: VertexId,
    prev_cum: Distance,
) -> (DetSnapshot, Distance) {
    let prev_servers = algo.servers();

    // Capture pre-step state needed for decision/state annotations.
    let pre_paging = match algo {
        DeterministicAlgo::Fifo(a) => Some(a.slot_states()),
        DeterministicAlgo::Lru(a) => Some(a.slot_states()),
        _ => None,
    };
    let pre_ldc_line = match algo {
        DeterministicAlgo::LazyDc(a) => a.line_virtual_positions().map(<[Rational]>::to_vec),
        _ => None,
    };
    let pre_ldc_tree = match algo {
        DeterministicAlgo::LazyDc(a) => a.tree_virtual_positions().map(<[TreePoint]>::to_vec),
        _ => None,
    };
    let pre_balance = match algo {
        DeterministicAlgo::Balance(a) => Some((a.alpha(), a.cumulative_costs().to_vec())),
        _ => None,
    };
    let pre_wfa_scores = match algo {
        DeterministicAlgo::Wfa(a) if !prev_servers.contains(&req) => {
            Some(a.candidate_scores(metric, req))
        }
        _ => None,
    };

    // Execute the exact algorithm step.
    let step_cost_int = algo.serve(metric, req);
    let next_servers = algo.servers();

    let (moved_server, moved_from, is_hit) = if step_cost_int == 0 && prev_servers == next_servers {
        (None, None, true)
    } else {
        let moved = (0..prev_servers.len()).find(|&i| prev_servers[i] != next_servers[i]);
        let from = moved.map(|i| prev_servers[i]);
        (moved, from, moved.is_none())
    };

    let annotation = match algo {
        DeterministicAlgo::Greedy(_) => {
            if is_hit {
                AlgoStepAnnotation::Greedy {
                    distances: Vec::new(),
                    tied: false,
                }
            } else {
                let distances: Vec<Distance> =
                    prev_servers.iter().map(|&s| metric.dist(s, req)).collect();
                let min_d = distances.iter().copied().min();
                let tied = min_d
                    .map(|m| distances.iter().filter(|&&d| d == m).count() > 1)
                    .unwrap_or(false);
                AlgoStepAnnotation::Greedy { distances, tied }
            }
        }
        DeterministicAlgo::Fifo(a) => {
            let post_slots = a.slot_states();
            let action = infer_paging_action(pre_paging.as_deref().unwrap_or(&[]), req, is_hit);
            AlgoStepAnnotation::Paging {
                slots_ordered: order_paging_slots(&post_slots),
                action,
            }
        }
        DeterministicAlgo::Lru(a) => {
            let post_slots = a.slot_states();
            let action = infer_paging_action(pre_paging.as_deref().unwrap_or(&[]), req, is_hit);
            AlgoStepAnnotation::Paging {
                slots_ordered: order_paging_slots(&post_slots),
                action,
            }
        }
        DeterministicAlgo::LazyDc(a) => {
            if let Some(post_v) = a.line_virtual_positions() {
                let target_r = match metric {
                    MetricSpace::Line(line) => Rational::from_integer(line.coord(req)),
                    _ => Rational::zero(),
                };
                let arrived_virtual = post_v.iter().position(|&x| x == target_r);
                let tied = post_v.iter().filter(|&&x| x == target_r).count() > 1;
                AlgoStepAnnotation::LazyDcLine {
                    prev_virtual: pre_ldc_line.unwrap_or_default(),
                    virtual_pos: post_v.to_vec(),
                    arrived_virtual,
                    tied,
                }
            } else {
                let post_v = a.tree_virtual_positions().unwrap_or(&[]).to_vec();
                let target_p = TreePoint::Vertex(req);
                let arrived_virtual = post_v.iter().position(|&p| p == target_p);
                let tied = post_v.iter().filter(|&&p| p == target_p).count() > 1;
                AlgoStepAnnotation::LazyDcTree {
                    prev_virtual: pre_ldc_tree.unwrap_or_default(),
                    virtual_pos: post_v,
                    arrived_virtual,
                    tied,
                }
            }
        }
        DeterministicAlgo::Balance(a) => {
            let (alpha, pre_c) = pre_balance.unwrap_or((a.alpha(), Vec::new()));
            let (candidate_scores, tied) = if is_hit {
                (Vec::new(), false)
            } else {
                let scores: Vec<Rational> = prev_servers
                    .iter()
                    .enumerate()
                    .map(|(i, &s)| {
                        Rational::from_integer(pre_c[i])
                            + alpha * Rational::from_integer(metric.dist(s, req))
                    })
                    .collect();
                let min_s = scores.iter().min().copied();
                let tied = min_s
                    .map(|m| scores.iter().filter(|&&sc| sc == m).count() > 1)
                    .unwrap_or(false);
                (scores, tied)
            };
            AlgoStepAnnotation::Balance {
                alpha,
                cum_costs: a.cumulative_costs().to_vec(),
                candidate_scores,
                tied,
            }
        }
        DeterministicAlgo::Wfa(_) => {
            let scores = pre_wfa_scores.unwrap_or_default();
            let min_s = scores.iter().copied().min();
            let tied = min_s
                .map(|m| scores.iter().filter(|&&sc| sc == m).count() > 1)
                .unwrap_or(false);
            AlgoStepAnnotation::Wfa {
                candidate_scores: scores,
                tied,
            }
        }
    };

    let snap = DetSnapshot {
        prev_servers,
        servers: next_servers,
        moved_server,
        moved_from,
        is_hit,
        step_cost: BigRational::from_integer(BigInt::from(step_cost_int)),
        cum_cost: BigRational::from_integer(BigInt::from(prev_cum + step_cost_int)),
        annotation,
    };
    (snap, step_cost_int)
}

fn order_paging_slots(slots: &[(usize, VertexId, bool, u64)]) -> Vec<(usize, VertexId, bool)> {
    let mut occupied: Vec<(usize, VertexId, u64)> = slots
        .iter()
        .filter(|&&(_, _, occ, _)| occ)
        .map(|&(idx, v, _, ts)| (idx, v, ts))
        .collect();
    occupied.sort_by_key(|&(idx, _, ts)| (ts, idx));

    let mut out: Vec<(usize, VertexId, bool)> = occupied
        .into_iter()
        .map(|(idx, v, _)| (idx, v, true))
        .collect();
    for &(idx, v, occ, _) in slots {
        if !occ {
            out.push((idx, v, false));
        }
    }
    out
}

fn infer_paging_action(
    pre_slots: &[(usize, VertexId, bool, u64)],
    req: VertexId,
    is_hit: bool,
) -> PagingAction {
    if is_hit || pre_slots.iter().any(|&(_, v, occ, _)| occ && v == req) {
        return PagingAction::Hit;
    }
    if let Some(&(slot, _, _, _)) = pre_slots.iter().find(|&&(_, _, occ, _)| !occ) {
        return PagingAction::FillEmpty { slot };
    }
    let &(slot, evicted_vertex, _, _) = pre_slots
        .iter()
        .min_by_key(|&&(idx, _, _, ts)| (ts, idx))
        .expect("k >= 1 required");
    PagingAction::Evict {
        slot,
        evicted_vertex,
    }
}

fn replay_harmonic(
    witness: &Witness,
    algorithm: AlgorithmKind,
    metric: MetricSpace,
) -> Result<VisualTrace, String> {
    let n = metric.num_vertices();
    let mut algo_k = HarmonicAlgo::new(&witness.initial_k);
    let mut algo_k1 = HarmonicAlgo::new(&witness.initial_k1);

    let mut rows = Vec::with_capacity(witness.sequence.len() + 1);
    rows.push(StepRow {
        step: 0,
        request: None,
        side_k: SnapshotState::Harmonic(build_harmonic_snapshot(
            &algo_k,
            n,
            BigRational::zero(),
            BigRational::zero(),
        )),
        side_k1: SnapshotState::Harmonic(build_harmonic_snapshot(
            &algo_k1,
            n,
            BigRational::zero(),
            BigRational::zero(),
        )),
        step_delta: BigRational::zero(),
        cum_delta: BigRational::zero(),
        is_first_diverge: false,
        is_penalty: false,
        is_advantage: false,
        is_anomaly_origin: false,
    });

    let mut seen_states: HashMap<(HarmonicAlgo, HarmonicAlgo), (usize, BigRational)> =
        HashMap::new();
    seen_states.insert((algo_k.clone(), algo_k1.clone()), (0, BigRational::zero()));

    let mut cum_k = BigRational::zero();
    let mut cum_k1 = BigRational::zero();
    let mut first_diverge_step: Option<usize> = None;
    let mut anomaly_origin_step: Option<usize> = None;
    let mut in_seq_cycle: Option<(usize, usize)> = None;

    for (idx, &req) in witness.sequence.iter().enumerate() {
        let step_num = idx + 1;
        let sc_k = algo_k.serve(&metric, req);
        let sc_k1 = algo_k1.serve(&metric, req);
        cum_k += &sc_k;
        cum_k1 += &sc_k1;

        let step_delta = &sc_k1 - &sc_k;
        let cum_delta = &cum_k1 - &cum_k;

        let is_first_diverge = if first_diverge_step.is_none() && sc_k1 != sc_k {
            first_diverge_step = Some(step_num);
            true
        } else {
            false
        };

        let is_anomaly_origin = if anomaly_origin_step.is_none() && cum_delta.is_positive() {
            anomaly_origin_step = Some(step_num);
            true
        } else {
            false
        };

        if in_seq_cycle.is_none() {
            let key = (algo_k.clone(), algo_k1.clone());
            if let Some((prev_step, prev_delta)) = seen_states.get(&key) {
                if (&cum_delta - prev_delta).is_positive() {
                    in_seq_cycle = Some((*prev_step, step_num));
                } else if &cum_delta < prev_delta {
                    seen_states.insert(key, (step_num, cum_delta.clone()));
                }
            } else {
                seen_states.insert(key, (step_num, cum_delta.clone()));
            }
        }

        rows.push(StepRow {
            step: step_num,
            request: Some(req),
            side_k: SnapshotState::Harmonic(build_harmonic_snapshot(
                &algo_k,
                n,
                sc_k,
                cum_k.clone(),
            )),
            side_k1: SnapshotState::Harmonic(build_harmonic_snapshot(
                &algo_k1,
                n,
                sc_k1,
                cum_k1.clone(),
            )),
            is_penalty: step_delta.is_positive(),
            is_advantage: step_delta.is_negative(),
            step_delta,
            cum_delta,
            is_first_diverge,
            is_anomaly_origin,
        });
    }

    let block_repeat_cycle = witness.cycle_detected && in_seq_cycle.is_none();
    let is_anomaly = cum_k1 > cum_k;

    Ok(VisualTrace {
        algorithm,
        metric,
        rows,
        first_diverge_step,
        anomaly_origin_step,
        in_seq_cycle,
        block_repeat_cycle,
        is_anomaly,
    })
}

fn build_harmonic_snapshot(
    algo: &HarmonicAlgo,
    n: usize,
    step_cost: BigRational,
    cum_cost: BigRational,
) -> HarmonicSnapshot {
    let mut distribution: Vec<(Vec<VertexId>, BigRational)> = algo
        .distribution()
        .iter()
        .map(|(cfg, p)| (cfg.clone(), p.clone()))
        .collect();
    distribution.sort_by(|(ca, pa), (cb, pb)| pb.cmp(pa).then_with(|| ca.cmp(cb)));

    let mut vertex_occupancy = vec![BigRational::zero(); n];
    let mut vertex_presence = vec![BigRational::zero(); n];

    for (cfg, prob) in &distribution {
        for v in 0..n {
            let cnt = cfg.iter().filter(|&&x| x == v).count();
            if cnt > 0 {
                vertex_occupancy[v] += prob * BigRational::from_integer(BigInt::from(cnt));
                vertex_presence[v] += prob;
            }
        }
    }

    HarmonicSnapshot {
        step_cost,
        cum_cost,
        distribution,
        vertex_occupancy,
        vertex_presence,
    }
}
