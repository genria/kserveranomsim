//! Online $k$-server algorithms, offline OPT, and exact cost evaluation.

pub mod balance;
pub mod greedy;
pub mod harmonic;
pub mod lazy_dc;
pub mod opt;
pub mod paging;
pub mod wfa;

use std::fmt;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{Signed, Zero};
use serde::{Deserialize, Serialize};

use crate::metric::{Distance, Metric, MetricSpace, Rational, VertexId};

pub use balance::BalanceAlgo;
pub use greedy::GreedyAlgo;
pub use harmonic::HarmonicAlgo;
pub use lazy_dc::LazyDcAlgo;
pub use opt::{check_opt_monotonicity, offline_opt_cost};
pub use paging::{FifoAlgo, LruAlgo};
pub use wfa::{WfaAlgo, min_cost_matching};

/// Initial server placement regime comparing $k$ vs. $k + 1$ servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InitMode {
    /// All $k$ servers start at origin $o \in M$, and all $k+1$ servers start at $o$.
    Colocated,
    /// $S_k^{(0)}$ consists of $k$ distinct vertices and $S_{k+1}^{(0)} = S_k^{(0)} \cup \{p\}$.
    DistinctNested,
}

impl InitMode {
    /// Canonical lowercase label used in JSON witnesses and reports.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Colocated => "colocated",
            Self::DistinctNested => "distinct_nested",
        }
    }
}

impl fmt::Display for InitMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Pair of initial configurations `(S_k^{(0)}, S_{k+1}^{(0)})` under a chosen `InitMode`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitialConfigPair {
    pub mode: InitMode,
    pub k: usize,
    pub initial_k: Vec<VertexId>,
    pub initial_k1: Vec<VertexId>,
}

impl InitialConfigPair {
    /// Co-located initial configuration with all servers starting at `origin`.
    pub fn colocated(k: usize, origin: VertexId) -> Self {
        Self {
            mode: InitMode::Colocated,
            k,
            initial_k: vec![origin; k],
            initial_k1: vec![origin; k + 1],
        }
    }

    /// Distinct Nested initial configuration with `S_k = base` and `S_{k+1} = base + [extra]`.
    pub fn distinct_nested(base: Vec<VertexId>, extra: VertexId) -> Self {
        let k = base.len();
        let mut initial_k1 = base.clone();
        initial_k1.push(extra);
        Self {
            mode: InitMode::DistinctNested,
            k,
            initial_k: base,
            initial_k1,
        }
    }
}

/// Canonical state key used for exact cycle detection and dominance pruning in BFS.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AlgoStateKey {
    /// Paging state: `(pos, occupied, relative_rank)` per slot.
    Paging(Vec<(VertexId, bool, usize)>),
    /// Memoryless server positions.
    Positions(Vec<VertexId>),
    /// Balance state: `(positions, normalized_cumulative_costs)`.
    Balance {
        positions: Vec<VertexId>,
        norm_costs: Vec<Distance>,
    },
    /// Lazy DC on 1D line: `(physical_positions, virtual_rational_coords)`.
    LazyDcLine {
        physical: Vec<VertexId>,
        virtual_pos: Vec<Rational>,
    },
    /// Lazy DC on a tree: `(physical_positions, virtual_tree_points)`.
    LazyDcTree {
        physical: Vec<VertexId>,
        virtual_pos: Vec<crate::metric::TreePoint>,
    },
    /// WFA state: `(positions, normalized_work_function)`.
    Wfa {
        positions: Vec<VertexId>,
        norm_wf: Vec<Distance>,
    },
}

/// Common trait implemented by all deterministic lazy $k$-server algorithms.
pub trait KServerAlgo: Clone + Send {
    /// Short canonical algorithm identifier.
    fn name(&self) -> &'static str;

    /// Current physical server positions (length `k`).
    fn servers(&self) -> Vec<VertexId>;

    /// Serves request `req` on `metric`, returning exact integer movement cost.
    fn serve(&mut self, metric: &MetricSpace, req: VertexId) -> Distance;

    /// Canonical state key invariant under cost-constant shifts (for pruning & cycle detection).
    fn canonical_state(&self) -> AlgoStateKey;
}

/// Identifier for all target algorithms in v1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AlgorithmKind {
    Fifo,
    Lru,
    Greedy,
    LazyDc,
    Balance,
    Balance2,
    Wfa,
    Harmonic,
}

impl AlgorithmKind {
    /// Returns the canonical CLI / JSON identifier string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fifo => "fifo",
            Self::Lru => "lru",
            Self::Greedy => "greedy",
            Self::LazyDc => "lazy-dc",
            Self::Balance => "balance",
            Self::Balance2 => "balance2",
            Self::Wfa => "wfa",
            Self::Harmonic => "harmonic",
        }
    }

    /// Parses an algorithm identifier string (matching CLI / JSON witness names).
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "fifo" => Ok(Self::Fifo),
            "lru" => Ok(Self::Lru),
            "greedy" => Ok(Self::Greedy),
            "lazy-dc" => Ok(Self::LazyDc),
            "balance" => Ok(Self::Balance),
            "balance2" => Ok(Self::Balance2),
            "wfa" => Ok(Self::Wfa),
            "harmonic" => Ok(Self::Harmonic),
            other => Err(format!("unknown algorithm '{other}'")),
        }
    }

    /// Whether this algorithm is applicable to the given metric space.
    pub fn supports_metric(self, metric: &MetricSpace) -> bool {
        match self {
            Self::Fifo | Self::Lru => matches!(metric, MetricSpace::Uniform(_)),
            Self::LazyDc => matches!(metric, MetricSpace::Line(_) | MetricSpace::Tree(_)),
            Self::Greedy | Self::Balance | Self::Balance2 | Self::Wfa | Self::Harmonic => true,
        }
    }

    /// Whether this algorithm is applicable to a perturbed version of a witness's metric.
    pub fn supports_perturbed_metric(self, metric: &MetricSpace) -> bool {
        match self {
            Self::LazyDc => matches!(metric, MetricSpace::Line(_) | MetricSpace::Tree(_)),
            _ => true,
        }
    }

    /// Returns all v1 algorithms in canonical display order.
    pub fn all() -> &'static [AlgorithmKind] {
        &[
            Self::Fifo,
            Self::Lru,
            Self::Greedy,
            Self::LazyDc,
            Self::Balance,
            Self::Balance2,
            Self::Wfa,
            Self::Harmonic,
        ]
    }
}

impl fmt::Display for AlgorithmKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Concrete deterministic algorithm instance dispatched statically for tight search loops.
#[derive(Debug, Clone)]
pub enum DeterministicAlgo {
    Fifo(FifoAlgo),
    Lru(LruAlgo),
    Greedy(GreedyAlgo),
    LazyDc(LazyDcAlgo),
    Balance(BalanceAlgo),
    Wfa(WfaAlgo),
}

impl DeterministicAlgo {
    /// Constructs a deterministic algorithm instance from kind, metric, initial config, and mode.
    pub fn new(
        kind: AlgorithmKind,
        metric: &MetricSpace,
        initial: &[VertexId],
        mode: InitMode,
    ) -> Result<Self, String> {
        match kind {
            AlgorithmKind::Fifo => Ok(Self::Fifo(FifoAlgo::new(initial, mode))),
            AlgorithmKind::Lru => Ok(Self::Lru(LruAlgo::new(initial, mode))),
            AlgorithmKind::Greedy => Ok(Self::Greedy(GreedyAlgo::new(initial))),
            AlgorithmKind::LazyDc => Ok(Self::LazyDc(LazyDcAlgo::new(metric, initial)?)),
            AlgorithmKind::Balance => Ok(Self::Balance(BalanceAlgo::new(
                initial,
                Rational::from_integer(1),
            ))),
            AlgorithmKind::Balance2 => Ok(Self::Balance(BalanceAlgo::new(
                initial,
                Rational::from_integer(2),
            ))),
            AlgorithmKind::Wfa => Ok(Self::Wfa(WfaAlgo::new(metric, initial))),
            AlgorithmKind::Harmonic => {
                Err("harmonic is randomized and must use HarmonicAlgo".to_string())
            }
        }
    }
}

impl KServerAlgo for DeterministicAlgo {
    fn name(&self) -> &'static str {
        match self {
            Self::Fifo(a) => a.name(),
            Self::Lru(a) => a.name(),
            Self::Greedy(a) => a.name(),
            Self::LazyDc(a) => a.name(),
            Self::Balance(a) => a.name(),
            Self::Wfa(a) => a.name(),
        }
    }

    fn servers(&self) -> Vec<VertexId> {
        match self {
            Self::Fifo(a) => a.servers(),
            Self::Lru(a) => a.servers(),
            Self::Greedy(a) => a.servers(),
            Self::LazyDc(a) => a.servers(),
            Self::Balance(a) => a.servers(),
            Self::Wfa(a) => a.servers(),
        }
    }

    fn serve(&mut self, metric: &MetricSpace, req: VertexId) -> Distance {
        match self {
            Self::Fifo(a) => a.serve(metric, req),
            Self::Lru(a) => a.serve(metric, req),
            Self::Greedy(a) => a.serve(metric, req),
            Self::LazyDc(a) => a.serve(metric, req),
            Self::Balance(a) => a.serve(metric, req),
            Self::Wfa(a) => a.serve(metric, req),
        }
    }

    fn canonical_state(&self) -> AlgoStateKey {
        match self {
            Self::Fifo(a) => a.canonical_state(),
            Self::Lru(a) => a.canonical_state(),
            Self::Greedy(a) => a.canonical_state(),
            Self::LazyDc(a) => a.canonical_state(),
            Self::Balance(a) => a.canonical_state(),
            Self::Wfa(a) => a.canonical_state(),
        }
    }
}

/// Exact comparison metrics computed from `(cost_k, cost_k1)` on a request sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExactEvaluation {
    pub cost_k: BigRational,
    pub cost_k1: BigRational,
    /// `None` encodes `rho = +infinity` when `cost_k == 0` and `cost_k1 > 0`.
    pub ratio: Option<BigRational>,
    pub additive_diff: BigRational,
    pub per_request_diff: BigRational,
    pub normalized_diff: BigRational,
}

impl ExactEvaluation {
    /// Computes all anomaly metrics from exact `BigRational` costs, sequence length, and diameter.
    pub fn from_costs(
        cost_k: BigRational,
        cost_k1: BigRational,
        seq_len: usize,
        diameter: Distance,
    ) -> Self {
        let additive_diff = &cost_k1 - &cost_k;
        let ratio = if cost_k.is_zero() {
            if cost_k1.is_positive() {
                None
            } else {
                Some(BigRational::from_integer(BigInt::from(1)))
            }
        } else {
            Some(&cost_k1 / &cost_k)
        };
        let per_request_diff = if seq_len == 0 {
            BigRational::zero()
        } else {
            &additive_diff / BigRational::from_integer(BigInt::from(seq_len))
        };
        let normalized_diff = if diameter == 0 {
            BigRational::zero()
        } else {
            &additive_diff / BigRational::from_integer(BigInt::from(diameter))
        };
        Self {
            cost_k,
            cost_k1,
            ratio,
            additive_diff,
            per_request_diff,
            normalized_diff,
        }
    }

    /// Returns `true` iff this evaluation is a strict Belady-like anomaly (`cost_k1 > cost_k`).
    pub fn is_anomaly(&self) -> bool {
        self.cost_k1 > self.cost_k
    }

    /// Compares two evaluations by primary ranking metric `rho` (with `+inf` greatest),
    /// breaking ties by larger `additive_diff`.
    pub fn cmp_ratio(&self, other: &Self) -> std::cmp::Ordering {
        match (&self.ratio, &other.ratio) {
            (None, None) => self.additive_diff.cmp(&other.additive_diff),
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some(_), None) => std::cmp::Ordering::Less,
            (Some(a), Some(b)) => a
                .cmp(b)
                .then_with(|| self.additive_diff.cmp(&other.additive_diff)),
        }
    }
}

/// Formats an exact `BigRational` strictly as `"num/den"` (including `"/1"` for integers).
pub fn format_big_rational(r: &BigRational) -> String {
    format!("{}/{}", r.numer(), r.denom())
}

/// Formats an optional ratio as `"num/den"`, or `"inf"` when `None`.
pub fn format_ratio_opt(r: &Option<BigRational>) -> String {
    match r {
        Some(v) => format_big_rational(v),
        None => "inf".to_string(),
    }
}

/// Single step in an execution trace comparing $k$ vs. $k + 1$ servers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceStep {
    pub step: usize,
    pub request: VertexId,
    pub servers_k: Vec<VertexId>,
    pub step_cost_k: String,
    pub servers_k1: Vec<VertexId>,
    pub step_cost_k1: String,
}

/// Evaluates any v1 algorithm (deterministic or exact-DP Harmonic) on `(metric, init, sequence)`.
pub fn evaluate_sequence(
    kind: AlgorithmKind,
    metric: &MetricSpace,
    init: &InitialConfigPair,
    sequence: &[VertexId],
    record_trace: bool,
) -> Result<(ExactEvaluation, Vec<TraceStep>), String> {
    if kind == AlgorithmKind::Harmonic {
        return evaluate_harmonic(metric, init, sequence, record_trace);
    }

    let mut algo_k = DeterministicAlgo::new(kind, metric, &init.initial_k, init.mode)?;
    let mut algo_k1 = DeterministicAlgo::new(kind, metric, &init.initial_k1, init.mode)?;

    let mut cost_k: Distance = 0;
    let mut cost_k1: Distance = 0;
    let mut trace = if record_trace {
        Vec::with_capacity(sequence.len())
    } else {
        Vec::new()
    };

    for (idx, &req) in sequence.iter().enumerate() {
        let sc_k = algo_k.serve(metric, req);
        let sc_k1 = algo_k1.serve(metric, req);
        cost_k += sc_k;
        cost_k1 += sc_k1;
        if record_trace {
            trace.push(TraceStep {
                step: idx + 1,
                request: req,
                servers_k: algo_k.servers(),
                step_cost_k: format!("{sc_k}/1"),
                servers_k1: algo_k1.servers(),
                step_cost_k1: format!("{sc_k1}/1"),
            });
        }
    }

    let eval = ExactEvaluation::from_costs(
        BigRational::from_integer(BigInt::from(cost_k)),
        BigRational::from_integer(BigInt::from(cost_k1)),
        sequence.len(),
        metric.diameter(),
    );
    Ok((eval, trace))
}

fn evaluate_harmonic(
    metric: &MetricSpace,
    init: &InitialConfigPair,
    sequence: &[VertexId],
    record_trace: bool,
) -> Result<(ExactEvaluation, Vec<TraceStep>), String> {
    let mut algo_k = HarmonicAlgo::new(&init.initial_k);
    let mut algo_k1 = HarmonicAlgo::new(&init.initial_k1);

    let mut cost_k = BigRational::zero();
    let mut cost_k1 = BigRational::zero();
    let mut trace = if record_trace {
        Vec::with_capacity(sequence.len())
    } else {
        Vec::new()
    };

    for (idx, &req) in sequence.iter().enumerate() {
        let sc_k = algo_k.serve(metric, req);
        let sc_k1 = algo_k1.serve(metric, req);
        cost_k += &sc_k;
        cost_k1 += &sc_k1;
        if record_trace {
            trace.push(TraceStep {
                step: idx + 1,
                request: req,
                servers_k: algo_k.mode_config(),
                step_cost_k: format_big_rational(&sc_k),
                servers_k1: algo_k1.mode_config(),
                step_cost_k1: format_big_rational(&sc_k1),
            });
        }
    }

    let eval = ExactEvaluation::from_costs(cost_k, cost_k1, sequence.len(), metric.diameter());
    Ok((eval, trace))
}
