//! Search orchestration, witness data structures, and near-miss tracking.

pub mod exact;
pub mod heuristic;

use serde::{Deserialize, Serialize};

use crate::algo::{
    AlgorithmKind, ExactEvaluation, InitMode, InitialConfigPair, TraceStep, format_big_rational,
    format_ratio_opt,
};
use crate::metric::{MetricSpace, MetricSpec, VertexId};

/// Post-discovery classification of whether an anomaly survives metric perturbation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TieBreakTag {
    /// Survives integer-scaled perturbation (`*100 +/- 1`) without relying on exact ties.
    Strict,
    /// Relies on deterministic tie-breaking and disappears under perturbation.
    TieDependent,
    /// Not yet evaluated against perturbations.
    Unchecked,
}

/// Serialized exact cost metrics matching the canonical JSON witness schema (PLAN.md §6.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WitnessMetrics {
    pub cost_k: String,
    pub cost_k1: String,
    pub ratio: String,
    pub additive_diff: String,
    pub per_request_diff: String,
    pub normalized_diff: String,
}

impl From<&ExactEvaluation> for WitnessMetrics {
    fn from(eval: &ExactEvaluation) -> Self {
        Self {
            cost_k: format_big_rational(&eval.cost_k),
            cost_k1: format_big_rational(&eval.cost_k1),
            ratio: format_ratio_opt(&eval.ratio),
            additive_diff: format_big_rational(&eval.additive_diff),
            per_request_diff: format_big_rational(&eval.per_request_diff),
            normalized_diff: format_big_rational(&eval.normalized_diff),
        }
    }
}

/// Canonical JSON witness for a discovered Belady-like anomaly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Witness {
    pub id: String,
    pub algorithm: String,
    pub metric: MetricSpec,
    pub k: usize,
    pub init_mode: InitMode,
    pub initial_k: Vec<VertexId>,
    pub initial_k1: Vec<VertexId>,
    pub sequence: Vec<VertexId>,
    pub metrics: WitnessMetrics,
    pub tie_break_tag: TieBreakTag,
    pub cycle_detected: bool,
    pub seed: u64,
    pub trace: Vec<TraceStep>,
}

/// Internal candidate result produced by Tier 1 / Tier 2 searches before serialization.
#[derive(Debug, Clone)]
pub struct SearchHit {
    pub algorithm: AlgorithmKind,
    pub metric: MetricSpace,
    pub init: InitialConfigPair,
    pub sequence: Vec<VertexId>,
    pub eval: ExactEvaluation,
}

/// Near-miss sequence retained when no strict anomaly is discovered (`rho <= 1`).
#[derive(Debug, Clone)]
pub struct NearMiss {
    pub algorithm: AlgorithmKind,
    pub metric_label: String,
    pub k: usize,
    pub init_mode: InitMode,
    pub initial_k: Vec<VertexId>,
    pub initial_k1: Vec<VertexId>,
    pub sequence: Vec<VertexId>,
    pub eval: ExactEvaluation,
}

/// Outcome of searching a single `(algorithm, metric, init_pair)` instance.
#[derive(Debug, Clone)]
pub struct SearchOutcome {
    /// Best anomaly discovered (maximizing ratio, preferring shorter length on ties), if any.
    pub best_anomaly: Option<SearchHit>,
    /// Top near-miss sequences (`cost_k1 <= cost_k`) maximizing `rho <= 1`.
    pub near_misses: Vec<NearMiss>,
    /// Total search states / sequences evaluated.
    pub states_evaluated: u64,
}
