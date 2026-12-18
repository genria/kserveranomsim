//! Uniform metric space $K_n$ where $d(u, v) = 1$ for $u \neq v$.

use crate::metric::{Distance, Metric, MetricError, VertexId};

/// Uniform metric space on `n` vertices (standard paging metric).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UniformMetric {
    n: usize,
}

impl UniformMetric {
    /// Constructs a uniform metric $K_n$ with `n >= 1` vertices.
    pub fn new(n: usize) -> Result<Self, MetricError> {
        if n == 0 {
            return Err(MetricError::EmptyMetric);
        }
        Ok(Self { n })
    }
}

impl Metric for UniformMetric {
    fn num_vertices(&self) -> usize {
        self.n
    }

    #[inline]
    fn dist(&self, u: VertexId, v: VertexId) -> Distance {
        debug_assert!(u < self.n && v < self.n);
        if u == v { 0 } else { 1 }
    }

    fn diameter(&self) -> Distance {
        if self.n <= 1 { 0 } else { 1 }
    }

    fn kind(&self) -> &'static str {
        "uniform"
    }

    fn label(&self) -> String {
        format!("uniform_n{}", self.n)
    }
}
