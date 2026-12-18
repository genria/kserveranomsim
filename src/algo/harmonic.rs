//! Exact `BigRational` expected-cost DP for the randomized Lazy Harmonic $k$-server algorithm.
//!
//! Maintains a deterministic `BTreeMap<Vec<VertexId>, BigRational>` mapping each reachable
//! sorted $k$-multiset configuration to its exact probability mass. Because Harmonic's
//! transition probabilities depend only on server distances to `req` (never on server indices),
//! representing configurations as sorted $k$-multisets is exact and collapses up to $k!$
//! equivalent permutations.

use std::collections::BTreeMap;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Zero};

use crate::metric::{Metric, MetricSpace, VertexId};

/// Exact probability-distribution DP state for the Lazy Harmonic algorithm.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HarmonicAlgo {
    /// Sorted `k`-multiset -> exact probability mass (sums to `1`).
    distribution: BTreeMap<Vec<VertexId>, BigRational>,
    k: usize,
}

impl HarmonicAlgo {
    /// Constructs a Harmonic distribution with probability `1` at `initial` (sorted).
    pub fn new(initial: &[VertexId]) -> Self {
        let mut sorted = initial.to_vec();
        sorted.sort_unstable();
        let mut distribution = BTreeMap::new();
        distribution.insert(sorted, BigRational::one());
        Self {
            distribution,
            k: initial.len(),
        }
    }

    /// Returns the exact probability distribution over reachable sorted $k$-multisets.
    pub fn distribution(&self) -> &BTreeMap<Vec<VertexId>, BigRational> {
        &self.distribution
    }

    /// Returns the highest-probability configuration (mode), tie-breaking lexicographically.
    pub fn mode_config(&self) -> Vec<VertexId> {
        self.distribution
            .iter()
            .max_by(|(cfg_a, p_a), (cfg_b, p_b)| p_a.cmp(p_b).then_with(|| cfg_b.cmp(cfg_a)))
            .map(|(cfg, _)| cfg.clone())
            .unwrap_or_default()
    }

    /// Serves request `req`, updating the exact configuration distribution and returning
    /// the exact `BigRational` expected step cost $\mathbb{E}[\text{step\_cost}_t]$.
    pub fn serve(&mut self, metric: &MetricSpace, req: VertexId) -> BigRational {
        let mut next_dist: BTreeMap<Vec<VertexId>, BigRational> = BTreeMap::new();
        let mut expected_step_cost = BigRational::zero();

        for (cfg, prob) in &self.distribution {
            if cfg.binary_search(&req).is_ok() {
                // Lazy hit: zero cost, configuration unchanged.
                *next_dist
                    .entry(cfg.clone())
                    .or_insert_with(BigRational::zero) += prob;
                continue;
            }

            // Compute inverse-distance weights w_i = 1 / d(s_i, req).
            let mut weights: Vec<BigRational> = Vec::with_capacity(self.k);
            let mut w_sum = BigRational::zero();
            for &s in cfg {
                let d = metric.dist(s, req);
                debug_assert!(d > 0);
                let w = BigRational::new(BigInt::from(1), BigInt::from(d));
                w_sum += &w;
                weights.push(w);
            }

            // Expected step cost conditioned on `cfg` is sum_i (w_i / w_sum) * d_i = k / w_sum.
            let cond_cost = BigRational::from_integer(BigInt::from(self.k)) / &w_sum;
            expected_step_cost += prob * cond_cost;

            // Transition mass for moving each server slot i to `req`.
            for (i, w_i) in weights.iter().enumerate() {
                let trans_prob = prob * (w_i / &w_sum);
                let mut next_cfg = cfg.clone();
                next_cfg[i] = req;
                next_cfg.sort_unstable();
                *next_dist.entry(next_cfg).or_insert_with(BigRational::zero) += trans_prob;
            }
        }

        self.distribution = next_dist;
        expected_step_cost
    }
}
