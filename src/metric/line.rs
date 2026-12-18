//! 1D Line metric space with strictly increasing integer coordinates.

use crate::metric::{Distance, Metric, MetricError, VertexId};

/// Discrete 1D line metric with sorted integer coordinates $0 = x_0 < x_1 < \dots < x_{m-1}$.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineMetric {
    coords: Vec<Distance>,
}

impl LineMetric {
    /// Constructs a 1D line metric from strictly increasing coordinates starting at `0`.
    pub fn new(coords: Vec<Distance>) -> Result<Self, MetricError> {
        if coords.is_empty() {
            return Err(MetricError::EmptyMetric);
        }
        if coords[0] != 0 {
            return Err(MetricError::InvalidLineCoordinates {
                reason: format!("first coordinate must be 0, got {}", coords[0]),
            });
        }
        for w in coords.windows(2) {
            if w[1] <= w[0] {
                return Err(MetricError::InvalidLineCoordinates {
                    reason: format!(
                        "coordinates must be strictly increasing, found {} followed by {}",
                        w[0], w[1]
                    ),
                });
            }
        }
        Ok(Self { coords })
    }

    /// Constructs a unit-spaced 1D grid `[0, 1, ..., n - 1]`.
    pub fn unit_grid(n: usize) -> Result<Self, MetricError> {
        if n == 0 {
            return Err(MetricError::EmptyMetric);
        }
        let coords = (0..n).map(|i| i as Distance).collect();
        Self::new(coords)
    }

    /// Constructs a 1D line metric from positive integer consecutive gaps.
    pub fn from_gaps(gaps: &[Distance]) -> Result<Self, MetricError> {
        let mut coords = Vec::with_capacity(gaps.len() + 1);
        coords.push(0);
        let mut acc: Distance = 0;
        for &g in gaps {
            if g <= 0 {
                return Err(MetricError::InvalidLineCoordinates {
                    reason: format!("gap must be positive, got {g}"),
                });
            }
            acc = acc
                .checked_add(g)
                .ok_or_else(|| MetricError::InvalidLineCoordinates {
                    reason: "coordinate overflow".to_string(),
                })?;
            coords.push(acc);
        }
        Self::new(coords)
    }

    /// Returns the sorted integer coordinates of all vertices.
    #[inline]
    pub fn coordinates(&self) -> &[Distance] {
        &self.coords
    }

    /// Returns the integer coordinate of vertex `v`.
    #[inline]
    pub fn coord(&self, v: VertexId) -> Distance {
        self.coords[v]
    }
}

impl Metric for LineMetric {
    fn num_vertices(&self) -> usize {
        self.coords.len()
    }

    #[inline]
    fn dist(&self, u: VertexId, v: VertexId) -> Distance {
        (self.coords[u] - self.coords[v]).abs()
    }

    fn diameter(&self) -> Distance {
        self.coords.last().copied().unwrap_or(0) - self.coords.first().copied().unwrap_or(0)
    }

    fn kind(&self) -> &'static str {
        "line"
    }

    fn label(&self) -> String {
        let parts: Vec<String> = self.coords.iter().map(|c| c.to_string()).collect();
        format!("line_{}", parts.join("_"))
    }
}
