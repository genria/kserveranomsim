//! Exact-arithmetic metric space definitions and axiom verification.
//!
//! All distances are exact 64-bit integers (`Distance = i64`), and continuous
//! virtual server positions (used by Lazy Double Coverage) use exact rationals
//! (`Rational = Ratio<i64>`).

pub mod general;
pub mod line;
pub mod tree;
pub mod uniform;

use std::fmt;

use num_rational::Ratio;
use rand::Rng;
use serde::{Deserialize, Serialize};

pub use general::GeneralMetric;
pub use line::LineMetric;
pub use tree::{TreeMetric, TreePoint};
pub use uniform::UniformMetric;

/// Zero-based vertex identifier in a finite metric space.
pub type VertexId = usize;

/// Zero-based server identifier (`0..k` or `0..k+1`).
pub type ServerId = usize;

/// Exact integer distance between vertices.
pub type Distance = i64;

/// Exact rational coordinate / scalar value.
pub type Rational = Ratio<i64>;

/// Errors returned when constructing or validating a metric space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetricError {
    /// Metric must contain at least one vertex.
    EmptyMetric,
    /// Distance matrix is not square or has wrong dimensions.
    DimensionMismatch { expected: usize, got: usize },
    /// Distance between two vertices is negative.
    NegativeDistance {
        u: VertexId,
        v: VertexId,
        d: Distance,
    },
    /// Diagonal entry `d(u, u)` is non-zero.
    NonZeroDiagonal { u: VertexId, d: Distance },
    /// Distinct vertices have zero distance (violates identity of indiscernibles).
    ZeroOffDiagonal { u: VertexId, v: VertexId },
    /// Symmetry violation: `d(u, v) != d(v, u)`.
    Asymmetric {
        u: VertexId,
        v: VertexId,
        d_uv: Distance,
        d_vu: Distance,
    },
    /// Triangle inequality violation: `d(u, w) > d(u, v) + d(v, w)`.
    TriangleViolation {
        u: VertexId,
        v: VertexId,
        w: VertexId,
        d_uw: Distance,
        d_uv: Distance,
        d_vw: Distance,
    },
    /// Invalid 1D line coordinates (must start at 0 and be strictly increasing).
    InvalidLineCoordinates { reason: String },
    /// Invalid tree specification (must be connected, acyclic, with positive integer weights).
    InvalidTree { reason: String },
    /// Invalid general graph specification (disconnected, non-positive weight, etc.).
    InvalidGraph { reason: String },
}

impl fmt::Display for MetricError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyMetric => write!(f, "metric space must have at least one vertex"),
            Self::DimensionMismatch { expected, got } => {
                write!(f, "dimension mismatch: expected {expected}, got {got}")
            }
            Self::NegativeDistance { u, v, d } => {
                write!(f, "negative distance d({u}, {v}) = {d}")
            }
            Self::NonZeroDiagonal { u, d } => {
                write!(f, "non-zero diagonal d({u}, {u}) = {d}")
            }
            Self::ZeroOffDiagonal { u, v } => {
                write!(f, "zero distance between distinct vertices {u} and {v}")
            }
            Self::Asymmetric { u, v, d_uv, d_vu } => {
                write!(
                    f,
                    "asymmetric distance: d({u}, {v}) = {d_uv} != d({v}, {u}) = {d_vu}"
                )
            }
            Self::TriangleViolation {
                u,
                v,
                w,
                d_uw,
                d_uv,
                d_vw,
            } => {
                write!(
                    f,
                    "triangle inequality violated: d({u}, {w}) = {d_uw} > d({u}, {v}) + d({v}, {w}) = {d_uv} + {d_vw}"
                )
            }
            Self::InvalidLineCoordinates { reason } => {
                write!(f, "invalid line coordinates: {reason}")
            }
            Self::InvalidTree { reason } => write!(f, "invalid tree metric: {reason}"),
            Self::InvalidGraph { reason } => write!(f, "invalid graph metric: {reason}"),
        }
    }
}

impl std::error::Error for MetricError {}

/// Common interface implemented by all finite exact-integer metric spaces.
pub trait Metric {
    /// Number of vertices `|M|`.
    fn num_vertices(&self) -> usize;

    /// Exact integer distance `d(u, v)`.
    fn dist(&self, u: VertexId, v: VertexId) -> Distance;

    /// Diameter `max_{u, v} d(u, v)` of the metric space.
    fn diameter(&self) -> Distance {
        let n = self.num_vertices();
        let mut diam = 0;
        for u in 0..n {
            for v in (u + 1)..n {
                diam = diam.max(self.dist(u, v));
            }
        }
        diam
    }

    /// Canonical metric family identifier (`"uniform"`, `"line"`, `"tree"`, or `"general"`).
    fn kind(&self) -> &'static str;

    /// Human-readable compact label for filenames and reports.
    fn label(&self) -> String;

    /// Full `n x n` distance matrix.
    fn distance_matrix(&self) -> Vec<Vec<Distance>> {
        let n = self.num_vertices();
        (0..n)
            .map(|u| (0..n).map(|v| self.dist(u, v)).collect())
            .collect()
    }

    /// Verifies identity of indiscernibles, non-negativity, symmetry, and the triangle inequality.
    fn validate(&self) -> Result<(), MetricError> {
        let n = self.num_vertices();
        if n == 0 {
            return Err(MetricError::EmptyMetric);
        }
        for u in 0..n {
            let d_uu = self.dist(u, u);
            if d_uu != 0 {
                return Err(MetricError::NonZeroDiagonal { u, d: d_uu });
            }
            for v in 0..n {
                let d_uv = self.dist(u, v);
                if d_uv < 0 {
                    return Err(MetricError::NegativeDistance { u, v, d: d_uv });
                }
                if u != v && d_uv == 0 {
                    return Err(MetricError::ZeroOffDiagonal { u, v });
                }
                let d_vu = self.dist(v, u);
                if d_uv != d_vu {
                    return Err(MetricError::Asymmetric { u, v, d_uv, d_vu });
                }
            }
        }
        for u in 0..n {
            for v in 0..n {
                let d_uv = self.dist(u, v);
                for w in 0..n {
                    let d_uw = self.dist(u, w);
                    let d_vw = self.dist(v, w);
                    if d_uw > d_uv.saturating_add(d_vw) {
                        return Err(MetricError::TriangleViolation {
                            u,
                            v,
                            w,
                            d_uw,
                            d_uv,
                            d_vw,
                        });
                    }
                }
            }
        }
        Ok(())
    }
}

/// Serializable specification of a metric space stored in JSON witnesses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricSpec {
    /// Metric family: `"uniform"`, `"line"`, `"tree"`, or `"general"`.
    pub kind: String,
    /// Number of vertices `|M|`.
    pub n: usize,
    /// Exact `n x n` integer distance matrix.
    pub distances: Vec<Vec<Distance>>,
    /// Sorted 1D integer coordinates (present for `"line"` metrics).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coordinates: Option<Vec<Distance>>,
    /// Undirected weighted tree edges `(u, v, weight)` (present for `"tree"` metrics).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edges: Option<Vec<(VertexId, VertexId, Distance)>>,
}

/// Unified concrete metric space enum supporting static dispatch and serialization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetricSpace {
    Uniform(UniformMetric),
    Line(LineMetric),
    Tree(TreeMetric),
    General(GeneralMetric),
}

impl MetricSpace {
    /// Returns the underlying `LineMetric` if this is a 1D line.
    pub fn as_line(&self) -> Option<&LineMetric> {
        match self {
            Self::Line(m) => Some(m),
            _ => None,
        }
    }

    /// Returns the underlying `TreeMetric` if this is a tree.
    pub fn as_tree(&self) -> Option<&TreeMetric> {
        match self {
            Self::Tree(m) => Some(m),
            _ => None,
        }
    }

    /// Converts this metric space into a serializable `MetricSpec`.
    pub fn to_spec(&self) -> MetricSpec {
        match self {
            Self::Uniform(m) => MetricSpec {
                kind: m.kind().to_string(),
                n: m.num_vertices(),
                distances: m.distance_matrix(),
                coordinates: None,
                edges: None,
            },
            Self::Line(m) => MetricSpec {
                kind: m.kind().to_string(),
                n: m.num_vertices(),
                distances: m.distance_matrix(),
                coordinates: Some(m.coordinates().to_vec()),
                edges: None,
            },
            Self::Tree(m) => MetricSpec {
                kind: m.kind().to_string(),
                n: m.num_vertices(),
                distances: m.distance_matrix(),
                coordinates: None,
                edges: Some(m.edges().to_vec()),
            },
            Self::General(m) => MetricSpec {
                kind: m.kind().to_string(),
                n: m.num_vertices(),
                distances: m.distance_matrix(),
                coordinates: None,
                edges: None,
            },
        }
    }

    /// Reconstructs a validated `MetricSpace` from a serialized `MetricSpec`, verifying that
    /// `spec.n` and `spec.distances` are consistent with the reconstructed metric.
    pub fn from_spec(spec: &MetricSpec) -> Result<Self, MetricError> {
        let metric = match spec.kind.as_str() {
            "uniform" => Self::Uniform(UniformMetric::new(spec.n)?),
            "line" => {
                let coords = spec.coordinates.as_ref().ok_or_else(|| {
                    MetricError::InvalidLineCoordinates {
                        reason: "missing coordinates field in line metric spec".to_string(),
                    }
                })?;
                if coords.len() != spec.n {
                    return Err(MetricError::DimensionMismatch {
                        expected: spec.n,
                        got: coords.len(),
                    });
                }
                Self::Line(LineMetric::new(coords.clone())?)
            }
            "tree" => {
                let edges = spec
                    .edges
                    .as_ref()
                    .ok_or_else(|| MetricError::InvalidTree {
                        reason: "missing edges field in tree metric spec".to_string(),
                    })?;
                Self::Tree(TreeMetric::new(spec.n, edges.clone())?)
            }
            "general" => {
                if spec.distances.len() != spec.n {
                    return Err(MetricError::DimensionMismatch {
                        expected: spec.n,
                        got: spec.distances.len(),
                    });
                }
                Self::General(GeneralMetric::from_matrix(spec.distances.clone())?)
            }
            other => {
                return Err(MetricError::InvalidGraph {
                    reason: format!("unknown metric kind '{other}'"),
                });
            }
        };

        let expected = metric.distance_matrix();
        if spec.distances != expected {
            return Err(MetricError::InvalidGraph {
                reason: format!(
                    "distance matrix in '{}' metric spec is inconsistent with its geometry",
                    spec.kind
                ),
            });
        }
        Ok(metric)
    }

    /// Generates an integer-scaled perturbation (`* scale +/- 1`) while preserving
    /// metric axioms and structural family where applicable (Line stays Line, Tree stays Tree).
    pub fn perturb_scaled<R: Rng>(
        &self,
        scale: Distance,
        rng: &mut R,
    ) -> Result<Self, MetricError> {
        match self {
            Self::Line(line) => {
                let coords = line.coordinates();
                let mut gaps = Vec::with_capacity(coords.len().saturating_sub(1));
                for w in coords.windows(2) {
                    let delta = if rng.gen_bool(0.5) { 1 } else { -1 };
                    gaps.push((w[1] - w[0]) * scale + delta);
                }
                Ok(Self::Line(LineMetric::from_gaps(&gaps)?))
            }
            Self::Tree(tree) => {
                let new_edges: Vec<(VertexId, VertexId, Distance)> = tree
                    .edges()
                    .iter()
                    .map(|&(u, v, w)| {
                        let delta = if rng.gen_bool(0.5) { 1 } else { -1 };
                        (u, v, w * scale + delta)
                    })
                    .collect();
                Ok(Self::Tree(TreeMetric::new(tree.num_vertices(), new_edges)?))
            }
            Self::Uniform(u) => {
                let n = u.num_vertices();
                let mut raw = vec![vec![0; n]; n];
                for i in 0..n {
                    for j in (i + 1)..n {
                        let delta = if rng.gen_bool(0.5) { 1 } else { -1 };
                        let val = scale + delta;
                        raw[i][j] = val;
                        raw[j][i] = val;
                    }
                }
                Ok(Self::General(GeneralMetric::from_matrix_closed(raw)?))
            }
            Self::General(g) => {
                let n = g.num_vertices();
                let mut raw = vec![vec![0; n]; n];
                for i in 0..n {
                    for j in (i + 1)..n {
                        let delta = if rng.gen_bool(0.5) { 1 } else { -1 };
                        let val = g.dist(i, j) * scale + delta;
                        raw[i][j] = val;
                        raw[j][i] = val;
                    }
                }
                Ok(Self::General(GeneralMetric::from_matrix_closed(raw)?))
            }
        }
    }

    /// Restricts the metric space to a sorted subset of active vertices (used for witness
    /// minimization). Returns the restricted metric and the vertex remapping `old_id -> new_id`.
    ///
    /// For `Tree`, drops unused leaves and contracts unused degree-2 vertices so the result
    /// remains a valid `TreeMetric` (Steiner branch vertices of degree >= 3 are retained).
    pub fn restrict(
        &self,
        active_vertices: &[VertexId],
    ) -> Result<(Self, Vec<Option<VertexId>>), MetricError> {
        let n = self.num_vertices();
        let mut active = vec![false; n];
        for &v in active_vertices {
            if v < n {
                active[v] = true;
            }
        }

        match self {
            Self::Uniform(_) => {
                let kept: Vec<VertexId> = (0..n).filter(|&v| active[v]).collect();
                let mut remap = vec![None; n];
                for (new_id, &old_id) in kept.iter().enumerate() {
                    remap[old_id] = Some(new_id);
                }
                Ok((Self::Uniform(UniformMetric::new(kept.len())?), remap))
            }
            Self::Line(line) => {
                let kept: Vec<VertexId> = (0..n).filter(|&v| active[v]).collect();
                if kept.is_empty() {
                    return Err(MetricError::EmptyMetric);
                }
                let origin = line.coordinates()[kept[0]];
                let new_coords: Vec<Distance> = kept
                    .iter()
                    .map(|&v| line.coordinates()[v] - origin)
                    .collect();
                let mut remap = vec![None; n];
                for (new_id, &old_id) in kept.iter().enumerate() {
                    remap[old_id] = Some(new_id);
                }
                Ok((Self::Line(LineMetric::new(new_coords)?), remap))
            }
            Self::Tree(tree) => {
                let (reduced_tree, remap) = tree.contract_unused(&active)?;
                Ok((Self::Tree(reduced_tree), remap))
            }
            Self::General(g) => {
                let kept: Vec<VertexId> = (0..n).filter(|&v| active[v]).collect();
                let m = kept.len();
                let mut mat = vec![vec![0; m]; m];
                for (i, &u) in kept.iter().enumerate() {
                    for (j, &v) in kept.iter().enumerate() {
                        mat[i][j] = g.dist(u, v);
                    }
                }
                let mut remap = vec![None; n];
                for (new_id, &old_id) in kept.iter().enumerate() {
                    remap[old_id] = Some(new_id);
                }
                Ok((Self::General(GeneralMetric::from_matrix(mat)?), remap))
            }
        }
    }
}

impl Metric for MetricSpace {
    fn num_vertices(&self) -> usize {
        match self {
            Self::Uniform(m) => m.num_vertices(),
            Self::Line(m) => m.num_vertices(),
            Self::Tree(m) => m.num_vertices(),
            Self::General(m) => m.num_vertices(),
        }
    }

    fn dist(&self, u: VertexId, v: VertexId) -> Distance {
        match self {
            Self::Uniform(m) => m.dist(u, v),
            Self::Line(m) => m.dist(u, v),
            Self::Tree(m) => m.dist(u, v),
            Self::General(m) => m.dist(u, v),
        }
    }

    fn diameter(&self) -> Distance {
        match self {
            Self::Uniform(m) => m.diameter(),
            Self::Line(m) => m.diameter(),
            Self::Tree(m) => m.diameter(),
            Self::General(m) => m.diameter(),
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Self::Uniform(m) => m.kind(),
            Self::Line(m) => m.kind(),
            Self::Tree(m) => m.kind(),
            Self::General(m) => m.kind(),
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Uniform(m) => m.label(),
            Self::Line(m) => m.label(),
            Self::Tree(m) => m.label(),
            Self::General(m) => m.label(),
        }
    }
}
