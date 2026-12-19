//! Exact integer Work Function Algorithm (WFA) over all $k$-multisets of vertices.
//!
//! Maintains $w_t(X)$ for every $k$-multiset $X \subseteq M$:
//! - Initialization: $w_0(X) = M(S^{(0)}, X)$, the exact minimum-cost bipartite matching.
//! - Move rule on request $r_t$: lazy hit if $r_t \in S$; otherwise move server $i$
//!   minimizing $w_{t-1}(S - s_i + r_t) + d(s_i, r_t)$, tie-breaking by lowest $i$.
//! - Update rule (exact via Lipschitz property of $w_{t-1}$):
//!   - $w_t(X) = w_{t-1}(X)$ if $r_t \in X$;
//!   - $w_t(X) = \min_{x \in X} \bigl(w_{t-1}(X - x + r_t) + d(x, r_t)\bigr)$ if $r_t \notin X$.

use std::collections::HashMap;
use std::sync::Arc;

use crate::algo::opt::enumerate_multisets;
use crate::algo::{AlgoStateKey, KServerAlgo};
use crate::metric::{Distance, Metric, MetricSpace, VertexId};

/// Shared precomputed state-index table for `(n, k)` so cloning `WfaAlgo` during search is cheap.
#[derive(Debug)]
struct WfaTable {
    states: Vec<Vec<VertexId>>,
    state_to_idx: HashMap<Vec<VertexId>, usize>,
}

impl WfaTable {
    fn new(n: usize, k: usize) -> Self {
        let states = enumerate_multisets(n, k);
        let mut state_to_idx = HashMap::with_capacity(states.len());
        for (idx, st) in states.iter().enumerate() {
            state_to_idx.insert(st.clone(), idx);
        }
        Self {
            states,
            state_to_idx,
        }
    }

    /// Looks up the index of the sorted multiset formed by replacing one occurrence of `old_v`
    /// with `new_v` inside `base_sorted`.
    fn replace_idx(&self, base_sorted: &[VertexId], old_v: VertexId, new_v: VertexId) -> usize {
        let mut buf = base_sorted.to_vec();
        let pos = buf
            .iter()
            .position(|&x| x == old_v)
            .expect("old_v must exist in multiset");
        buf[pos] = new_v;
        buf.sort_unstable();
        self.state_to_idx[&buf]
    }
}

/// Exact minimum-cost bipartite matching between two equal-length server configurations
/// via exact subset bitmask DP ($O(k \cdot 2^k)$, exact for all $k \le 12$).
pub fn min_cost_matching(metric: &MetricSpace, a: &[VertexId], b: &[VertexId]) -> Distance {
    let k = a.len();
    debug_assert_eq!(k, b.len());
    if k == 0 {
        return 0;
    }
    const INF: Distance = Distance::MAX / 4;
    let size = 1usize << k;
    let mut dp = vec![INF; size];
    dp[0] = 0;

    for mask in 0..size {
        let i = mask.count_ones() as usize;
        if i >= k {
            continue;
        }
        let base = dp[mask];
        if base >= INF {
            continue;
        }
        let u = a[i];
        for (j, &v) in b.iter().enumerate() {
            let bit = 1usize << j;
            if (mask & bit) == 0 {
                let cand = base + metric.dist(u, v);
                if cand < dp[mask | bit] {
                    dp[mask | bit] = cand;
                }
            }
        }
    }

    dp[size - 1]
}

/// Lazy Work Function Algorithm with exact integer DP table.
#[derive(Debug, Clone)]
pub struct WfaAlgo {
    table: Arc<WfaTable>,
    positions: Vec<VertexId>,
    wf: Vec<Distance>,
}

impl WfaAlgo {
    /// Constructs a WFA instance initialized with $w_0(X) = \text{matching}(S^{(0)}, X)$.
    pub fn new(metric: &MetricSpace, initial: &[VertexId]) -> Self {
        let n = metric.num_vertices();
        let k = initial.len();
        let table = Arc::new(WfaTable::new(n, k));
        let wf: Vec<Distance> = table
            .states
            .iter()
            .map(|st| min_cost_matching(metric, initial, st))
            .collect();
        Self {
            table,
            positions: initial.to_vec(),
            wf,
        }
    }

    /// Returns the current work function value $w_t(X)$ for a $k$-multiset `config`.
    pub fn work_value(&self, config: &[VertexId]) -> Distance {
        let mut sorted = config.to_vec();
        sorted.sort_unstable();
        let idx = self.table.state_to_idx[&sorted];
        self.wf[idx]
    }

    /// Returns all enumerated $k$-multisets and their current work function values.
    pub fn table_entries(&self) -> impl Iterator<Item = (&[VertexId], Distance)> {
        self.table
            .states
            .iter()
            .map(Vec::as_slice)
            .zip(self.wf.iter().copied())
    }

    /// Returns the candidate move scores `w_{t-1}(S - s_i + req) + d(s_i, req)` for each server `i`.
    pub fn candidate_scores(&self, metric: &MetricSpace, req: VertexId) -> Vec<Distance> {
        let mut cur_sorted = self.positions.clone();
        cur_sorted.sort_unstable();
        self.positions
            .iter()
            .map(|&s_i| {
                let target_idx = self.table.replace_idx(&cur_sorted, s_i, req);
                self.wf[target_idx] + metric.dist(s_i, req)
            })
            .collect()
    }

    /// Updates `self.wf` from $w_{t-1}$ to $w_t$ upon observing request `req`.
    fn update_work_function(&mut self, metric: &MetricSpace, req: VertexId) {
        let num_states = self.table.states.len();
        let mut next_wf = vec![0; num_states];
        for (idx, st) in self.table.states.iter().enumerate() {
            if st.binary_search(&req).is_ok() {
                // Lipschitz invariant: if req is already in X, w_t(X) == w_{t-1}(X).
                next_wf[idx] = self.wf[idx];
            } else {
                // Otherwise w_t(X) = min_{x in X} (w_{t-1}(X - x + req) + d(x, req)).
                let mut best = Distance::MAX;
                for (pos, &x) in st.iter().enumerate() {
                    if pos > 0 && st[pos] == st[pos - 1] {
                        continue;
                    }
                    let nbr_idx = self.table.replace_idx(st, x, req);
                    let cand = self.wf[nbr_idx] + metric.dist(x, req);
                    if cand < best {
                        best = cand;
                    }
                }
                next_wf[idx] = best;
            }
        }
        self.wf = next_wf;
    }
}

impl KServerAlgo for WfaAlgo {
    fn name(&self) -> &'static str {
        "wfa"
    }

    fn servers(&self) -> Vec<VertexId> {
        self.positions.clone()
    }

    fn serve(&mut self, metric: &MetricSpace, req: VertexId) -> Distance {
        let step_cost = if self.positions.contains(&req) {
            0
        } else {
            // Choose server i minimizing w_{t-1}(S - s_i + req) + d(s_i, req), tie-break lowest i.
            let mut cur_sorted = self.positions.clone();
            cur_sorted.sort_unstable();
            let chosen = (0..self.positions.len())
                .min_by_key(|&i| {
                    let s_i = self.positions[i];
                    let target_idx = self.table.replace_idx(&cur_sorted, s_i, req);
                    let score = self.wf[target_idx] + metric.dist(s_i, req);
                    (score, i)
                })
                .expect("k >= 1 required");
            let cost = metric.dist(self.positions[chosen], req);
            self.positions[chosen] = req;
            cost
        };

        // Always update w_t regardless of whether `req` was already covered.
        self.update_work_function(metric, req);
        step_cost
    }

    /// Normalizes the work function by subtracting `min_X w_t(X)` so shifted tables match
    /// during exact cycle detection and BFS dominance pruning.
    fn canonical_state(&self) -> AlgoStateKey {
        let min_w = self.wf.iter().copied().min().unwrap_or(0);
        let norm_wf = self.wf.iter().map(|&w| w - min_w).collect();
        AlgoStateKey::Wfa {
            positions: self.positions.clone(),
            norm_wf,
        }
    }
}
