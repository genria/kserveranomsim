//! Lazy Balance($\alpha$) $k$-server algorithm with exact rational scaling parameter $\alpha$.

use crate::algo::{AlgoStateKey, KServerAlgo};
use crate::metric::{Distance, Metric, MetricSpace, Rational, VertexId};

/// Lazy Balance($\alpha$) algorithm maintaining cumulative distance `c_i` per server.
///
/// On a miss at `req`, moves server `i` minimizing `c_i + alpha * d(s_i, req)`,
/// breaking ties by lowest server index.
#[derive(Debug, Clone)]
pub struct BalanceAlgo {
    alpha: Rational,
    positions: Vec<VertexId>,
    cum_costs: Vec<Distance>,
}

impl BalanceAlgo {
    /// Constructs a Balance($\alpha$) instance starting at `initial` with zero cumulative costs.
    pub fn new(initial: &[VertexId], alpha: Rational) -> Self {
        let k = initial.len();
        Self {
            alpha,
            positions: initial.to_vec(),
            cum_costs: vec![0; k],
        }
    }

    /// Returns the per-server cumulative movement costs `c_0, ..., c_{k-1}`.
    pub fn cumulative_costs(&self) -> &[Distance] {
        &self.cum_costs
    }

    /// Returns the exact rational scaling parameter $\alpha$.
    pub fn alpha(&self) -> Rational {
        self.alpha
    }
}

impl KServerAlgo for BalanceAlgo {
    fn name(&self) -> &'static str {
        if self.alpha == Rational::from_integer(1) {
            "balance"
        } else if self.alpha == Rational::from_integer(2) {
            "balance2"
        } else {
            "balance_alpha"
        }
    }

    fn servers(&self) -> Vec<VertexId> {
        self.positions.clone()
    }

    fn serve(&mut self, metric: &MetricSpace, req: VertexId) -> Distance {
        if self.positions.contains(&req) {
            return 0;
        }
        let chosen = (0..self.positions.len())
            .min_by(|&a, &b| {
                let score_a = Rational::from_integer(self.cum_costs[a])
                    + self.alpha * Rational::from_integer(metric.dist(self.positions[a], req));
                let score_b = Rational::from_integer(self.cum_costs[b])
                    + self.alpha * Rational::from_integer(metric.dist(self.positions[b], req));
                score_a.cmp(&score_b).then_with(|| a.cmp(&b))
            })
            .expect("k >= 1 required");

        let step_cost = metric.dist(self.positions[chosen], req);
        self.positions[chosen] = req;
        self.cum_costs[chosen] += step_cost;
        step_cost
    }

    /// Shifts cumulative costs by subtracting `min_j c_j`, since an additive constant
    /// across all servers never changes future argmin decisions.
    fn canonical_state(&self) -> AlgoStateKey {
        let min_c = self.cum_costs.iter().copied().min().unwrap_or(0);
        let norm_costs = self.cum_costs.iter().map(|&c| c - min_c).collect();
        AlgoStateKey::Balance {
            positions: self.positions.clone(),
            norm_costs,
        }
    }
}
