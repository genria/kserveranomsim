//! Lazy Greedy $k$-server algorithm.

use crate::algo::{AlgoStateKey, KServerAlgo};
use crate::metric::{Distance, Metric, MetricSpace, VertexId};

/// Lazy memoryless Greedy algorithm: moves the nearest server to `req`,
/// breaking ties by lowest server index.
#[derive(Debug, Clone)]
pub struct GreedyAlgo {
    positions: Vec<VertexId>,
}

impl GreedyAlgo {
    /// Constructs a Greedy instance starting at `initial`.
    pub fn new(initial: &[VertexId]) -> Self {
        Self {
            positions: initial.to_vec(),
        }
    }
}

impl KServerAlgo for GreedyAlgo {
    fn name(&self) -> &'static str {
        "greedy"
    }

    fn servers(&self) -> Vec<VertexId> {
        self.positions.clone()
    }

    fn serve(&mut self, metric: &MetricSpace, req: VertexId) -> Distance {
        if self.positions.contains(&req) {
            return 0;
        }
        let best = (0..self.positions.len())
            .min_by_key(|&i| (metric.dist(self.positions[i], req), i))
            .expect("k >= 1 required");
        let cost = metric.dist(self.positions[best], req);
        self.positions[best] = req;
        cost
    }

    fn canonical_state(&self) -> AlgoStateKey {
        AlgoStateKey::Positions(self.positions.clone())
    }
}
