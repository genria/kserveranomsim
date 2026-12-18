//! General finite integer metric spaces with Floyd-Warshall shortest-path closure.

use crate::metric::{Distance, Metric, MetricError, VertexId};

/// Arbitrary finite metric space represented by a validated flat `n * n` integer distance matrix.
#[derive(Debug, Clone)]
pub struct GeneralMetric {
    n: usize,
    dists: Vec<Distance>,
    tag: Option<String>,
}

impl PartialEq for GeneralMetric {
    fn eq(&self, other: &Self) -> bool {
        self.n == other.n && self.dists == other.dists
    }
}

impl Eq for GeneralMetric {}

impl GeneralMetric {
    /// Constructs a general metric directly from an `n x n` distance matrix, validating all axioms.
    pub fn from_matrix(matrix: Vec<Vec<Distance>>) -> Result<Self, MetricError> {
        Self::from_matrix_with_tag(matrix, None)
    }

    /// Constructs a general metric with a custom descriptive tag (e.g. `"C5"`).
    pub fn from_matrix_with_tag(
        matrix: Vec<Vec<Distance>>,
        tag: Option<String>,
    ) -> Result<Self, MetricError> {
        let n = matrix.len();
        if n == 0 {
            return Err(MetricError::EmptyMetric);
        }
        let mut flat = Vec::with_capacity(n * n);
        for row in matrix {
            if row.len() != n {
                return Err(MetricError::DimensionMismatch {
                    expected: n,
                    got: row.len(),
                });
            }
            flat.extend(row);
        }
        let metric = Self {
            n,
            dists: flat,
            tag,
        };
        metric.validate()?;
        Ok(metric)
    }

    /// Takes a symmetric matrix with non-negative entries (positive off-diagonal, zero diagonal),
    /// closes it under Floyd-Warshall shortest paths to guarantee the triangle inequality,
    /// and validates the resulting metric.
    pub fn from_matrix_closed(matrix: Vec<Vec<Distance>>) -> Result<Self, MetricError> {
        let n = matrix.len();
        if n == 0 {
            return Err(MetricError::EmptyMetric);
        }
        let mut flat = vec![0; n * n];
        for (i, row) in matrix.iter().enumerate() {
            if row.len() != n {
                return Err(MetricError::DimensionMismatch {
                    expected: n,
                    got: row.len(),
                });
            }
            for (j, &val) in row.iter().enumerate() {
                if i == j && val != 0 {
                    return Err(MetricError::NonZeroDiagonal { u: i, d: val });
                }
                if i != j && val <= 0 {
                    return Err(if val < 0 {
                        MetricError::NegativeDistance { u: i, v: j, d: val }
                    } else {
                        MetricError::ZeroOffDiagonal { u: i, v: j }
                    });
                }
                flat[i * n + j] = val;
            }
        }
        for i in 0..n {
            for j in (i + 1)..n {
                if flat[i * n + j] != flat[j * n + i] {
                    return Err(MetricError::Asymmetric {
                        u: i,
                        v: j,
                        d_uv: flat[i * n + j],
                        d_vu: flat[j * n + i],
                    });
                }
            }
        }

        // Floyd-Warshall shortest-path closure.
        for k in 0..n {
            for i in 0..n {
                let d_ik = flat[i * n + k];
                for j in 0..n {
                    let via_k = d_ik.saturating_add(flat[k * n + j]);
                    if via_k < flat[i * n + j] {
                        flat[i * n + j] = via_k;
                    }
                }
            }
        }

        let metric = Self {
            n,
            dists: flat,
            tag: None,
        };
        metric.validate()?;
        Ok(metric)
    }

    /// Constructs a general metric as the shortest-path metric of a connected weighted undirected graph.
    pub fn from_weighted_graph(
        n: usize,
        edges: &[(VertexId, VertexId, Distance)],
        tag: Option<String>,
    ) -> Result<Self, MetricError> {
        if n == 0 {
            return Err(MetricError::EmptyMetric);
        }
        const INF: Distance = Distance::MAX / 4;
        let mut flat = vec![INF; n * n];
        for i in 0..n {
            flat[i * n + i] = 0;
        }
        for &(u, v, w) in edges {
            if u >= n || v >= n {
                return Err(MetricError::InvalidGraph {
                    reason: format!("edge endpoint ({u}, {v}) out of bounds for n={n}"),
                });
            }
            if w <= 0 {
                return Err(MetricError::InvalidGraph {
                    reason: format!("edge ({u}, {v}) has non-positive weight {w}"),
                });
            }
            if u != v {
                flat[u * n + v] = flat[u * n + v].min(w);
                flat[v * n + u] = flat[v * n + u].min(w);
            }
        }

        for k in 0..n {
            for i in 0..n {
                let d_ik = flat[i * n + k];
                if d_ik == INF {
                    continue;
                }
                for j in 0..n {
                    let d_kj = flat[k * n + j];
                    if d_kj == INF {
                        continue;
                    }
                    let via_k = d_ik.saturating_add(d_kj);
                    if via_k < flat[i * n + j] {
                        flat[i * n + j] = via_k;
                    }
                }
            }
        }

        if flat.iter().any(|&d| d >= INF) {
            return Err(MetricError::InvalidGraph {
                reason: "graph is disconnected".to_string(),
            });
        }

        let metric = Self {
            n,
            dists: flat,
            tag,
        };
        metric.validate()?;
        Ok(metric)
    }

    /// Constructs the unweighted cycle graph metric $C_n$ ($n \ge 3$).
    pub fn cycle(n: usize) -> Result<Self, MetricError> {
        if n < 3 {
            return Err(MetricError::InvalidGraph {
                reason: format!("cycle requires n >= 3, got {n}"),
            });
        }
        let edges: Vec<(VertexId, VertexId, Distance)> =
            (0..n).map(|i| (i, (i + 1) % n, 1)).collect();
        Self::from_weighted_graph(n, &edges, Some(format!("cycle_{n}")))
    }

    /// Constructs a weighted cycle graph metric on `weights.len()` vertices.
    pub fn weighted_cycle(weights: &[Distance]) -> Result<Self, MetricError> {
        let n = weights.len();
        if n < 3 {
            return Err(MetricError::InvalidGraph {
                reason: format!("cycle requires n >= 3, got {n}"),
            });
        }
        let edges: Vec<(VertexId, VertexId, Distance)> = weights
            .iter()
            .enumerate()
            .map(|(i, &w)| (i, (i + 1) % n, w))
            .collect();
        let w_str: Vec<String> = weights.iter().map(|w| w.to_string()).collect();
        Self::from_weighted_graph(n, &edges, Some(format!("wcycle_{}", w_str.join("_"))))
    }
}

impl Metric for GeneralMetric {
    fn num_vertices(&self) -> usize {
        self.n
    }

    #[inline]
    fn dist(&self, u: VertexId, v: VertexId) -> Distance {
        self.dists[u * self.n + v]
    }

    fn kind(&self) -> &'static str {
        "general"
    }

    fn label(&self) -> String {
        if let Some(tag) = &self.tag {
            format!("general_{tag}")
        } else {
            format!("general_n{}", self.n)
        }
    }
}
