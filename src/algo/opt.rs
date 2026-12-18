//! Exact offline optimal (`OPT`) dynamic programming solver for monotonicity validation.
//!
//! By the triangle inequality, an offline $k$-server schedule can always be assumed lazy:
//! on request $r_t$, either $r_t$ is already covered (cost 0) or exactly one server moves
//! to $r_t$. Therefore DP over all sorted $k$-multisets computes exact `OPT(S^{(0)}, sigma)`.

use std::collections::HashMap;

use crate::algo::InitialConfigPair;
use crate::metric::{Distance, Metric, MetricSpace, VertexId};

/// Generates all sorted `k`-multisets of vertices in `0..n` in lexicographic order.
pub fn enumerate_multisets(n: usize, k: usize) -> Vec<Vec<VertexId>> {
    let mut out = Vec::new();
    let mut current = Vec::with_capacity(k);
    fn dfs(
        n: usize,
        k: usize,
        start: usize,
        current: &mut Vec<VertexId>,
        out: &mut Vec<Vec<VertexId>>,
    ) {
        if current.len() == k {
            out.push(current.clone());
            return;
        }
        for v in start..n {
            current.push(v);
            dfs(n, k, v, current, out);
            current.pop();
        }
    }
    dfs(n, k, 0, &mut current, &mut out);
    out
}

/// Computes the exact minimum-cost offline $k$-server cost on `sequence` starting from `initial`.
pub fn offline_opt_cost(
    metric: &MetricSpace,
    initial: &[VertexId],
    sequence: &[VertexId],
) -> Distance {
    let n = metric.num_vertices();
    let k = initial.len();
    let states = enumerate_multisets(n, k);
    let mut state_to_idx: HashMap<Vec<VertexId>, usize> = HashMap::with_capacity(states.len());
    for (idx, st) in states.iter().enumerate() {
        state_to_idx.insert(st.clone(), idx);
    }

    let mut init_sorted = initial.to_vec();
    init_sorted.sort_unstable();
    let init_idx = state_to_idx[&init_sorted];

    const INF: Distance = Distance::MAX / 4;
    let mut dp = vec![INF; states.len()];
    dp[init_idx] = 0;

    let mut next_dp = vec![INF; states.len()];
    let mut buf = Vec::with_capacity(k);

    for &req in sequence {
        next_dp.fill(INF);
        for (idx, &cost) in dp.iter().enumerate() {
            if cost >= INF {
                continue;
            }
            let st = &states[idx];
            if st.binary_search(&req).is_ok() {
                if cost < next_dp[idx] {
                    next_dp[idx] = cost;
                }
            } else {
                // Try moving each distinct vertex position in `st` to `req`.
                for i in 0..k {
                    if i > 0 && st[i] == st[i - 1] {
                        continue;
                    }
                    let moved_from = st[i];
                    let new_cost = cost + metric.dist(moved_from, req);
                    buf.clear();
                    buf.extend_from_slice(st);
                    buf[i] = req;
                    buf.sort_unstable();
                    let next_idx = state_to_idx[&buf];
                    if new_cost < next_dp[next_idx] {
                        next_dp[next_idx] = new_cost;
                    }
                }
            }
        }
        std::mem::swap(&mut dp, &mut next_dp);
    }

    dp.into_iter().min().unwrap_or(0)
}

/// Verifies the monotonicity invariant `OPT(S_{k+1}^{(0)}, seq) <= OPT(S_k^{(0)}, seq)`.
///
/// Returns `Ok((opt_k, opt_k1))` if monotonic, or `Err((opt_k, opt_k1))` if violated.
pub fn check_opt_monotonicity(
    metric: &MetricSpace,
    init: &InitialConfigPair,
    sequence: &[VertexId],
) -> Result<(Distance, Distance), (Distance, Distance)> {
    let opt_k = offline_opt_cost(metric, &init.initial_k, sequence);
    let opt_k1 = offline_opt_cost(metric, &init.initial_k1, sequence);
    if opt_k1 <= opt_k {
        Ok((opt_k, opt_k1))
    } else {
        Err((opt_k, opt_k1))
    }
}
