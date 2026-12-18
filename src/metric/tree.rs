//! Weighted tree and star metric spaces with precomputed exact path geometry.
//!
//! Precomputed shortest-path distances, next-hop routing tables, and canonical
//! continuous points (`TreePoint`) enable exact-rational Lazy Double Coverage
//! simulation on arbitrary weighted trees.

use std::collections::VecDeque;

use num_traits::Zero;

use crate::metric::{Distance, Metric, MetricError, Rational, VertexId};

/// Canonical representation of a continuous point on a weighted tree.
///
/// Any point coinciding with a vertex is represented as `TreePoint::Vertex(v)`.
/// Interior edge points satisfy `0 < offset < weight(edge_id)`, measured from
/// `edges[edge_id].0` toward `edges[edge_id].1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TreePoint {
    Vertex(VertexId),
    Edge { edge_id: usize, offset: Rational },
}

/// Finite tree metric with positive integer edge weights and precomputed paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeMetric {
    n: usize,
    /// Canonical undirected edges `(u, v, weight)` with `u < v` and `weight > 0`.
    edges: Vec<(VertexId, VertexId, Distance)>,
    /// Adjacency list: `adj[u]` holds `(neighbor, weight, edge_id)`.
    adj: Vec<Vec<(VertexId, Distance, usize)>>,
    /// Flat `n * n` shortest-path distance matrix.
    dists: Vec<Distance>,
    /// Flat `n * n` routing table: `next_hop[u * n + v]` is the first vertex
    /// after `u` on the unique simple path from `u` to `v` (or `u` if `u == v`).
    next_hop: Vec<VertexId>,
    /// Flat `n * n` edge index lookup for adjacent vertex pairs.
    edge_lookup: Vec<Option<usize>>,
}

impl TreeMetric {
    /// Constructs and validates a tree metric on `n` vertices from weighted undirected edges.
    pub fn new(
        n: usize,
        raw_edges: Vec<(VertexId, VertexId, Distance)>,
    ) -> Result<Self, MetricError> {
        if n == 0 {
            return Err(MetricError::EmptyMetric);
        }
        if raw_edges.len() != n - 1 {
            return Err(MetricError::InvalidTree {
                reason: format!(
                    "a tree on {n} vertices must have {} edges, got {}",
                    n - 1,
                    raw_edges.len()
                ),
            });
        }

        let mut edges = Vec::with_capacity(raw_edges.len());
        let mut adj = vec![Vec::new(); n];
        let mut edge_lookup = vec![None; n * n];

        for (edge_id, (a, b, w)) in raw_edges.into_iter().enumerate() {
            if a >= n || b >= n {
                return Err(MetricError::InvalidTree {
                    reason: format!("edge endpoint ({a}, {b}) out of bounds for n={n}"),
                });
            }
            if a == b {
                return Err(MetricError::InvalidTree {
                    reason: format!("self-loop on vertex {a}"),
                });
            }
            if w <= 0 {
                return Err(MetricError::InvalidTree {
                    reason: format!("edge ({a}, {b}) has non-positive weight {w}"),
                });
            }
            let (u, v) = if a < b { (a, b) } else { (b, a) };
            if edge_lookup[u * n + v].is_some() {
                return Err(MetricError::InvalidTree {
                    reason: format!("duplicate edge ({u}, {v})"),
                });
            }
            edges.push((u, v, w));
            adj[u].push((v, w, edge_id));
            adj[v].push((u, w, edge_id));
            edge_lookup[u * n + v] = Some(edge_id);
            edge_lookup[v * n + u] = Some(edge_id);
        }

        // BFS from every vertex simultaneously verifies connectivity (and thus acyclicity
        // given |E| = n - 1) and populates `dists` and `next_hop`.
        let mut dists = vec![-1; n * n];
        let mut next_hop = vec![0; n * n];

        for src in 0..n {
            dists[src * n + src] = 0;
            next_hop[src * n + src] = src;
            let mut queue = VecDeque::new();
            for &(nbr, w, _) in &adj[src] {
                dists[src * n + nbr] = w;
                next_hop[src * n + nbr] = nbr;
                queue.push_back((nbr, nbr));
            }
            while let Some((curr, first_step)) = queue.pop_front() {
                let d_curr = dists[src * n + curr];
                for &(nbr, w, _) in &adj[curr] {
                    if dists[src * n + nbr] == -1 {
                        dists[src * n + nbr] =
                            d_curr
                                .checked_add(w)
                                .ok_or_else(|| MetricError::InvalidTree {
                                    reason: "tree path distance overflow".to_string(),
                                })?;
                        next_hop[src * n + nbr] = first_step;
                        queue.push_back((nbr, first_step));
                    }
                }
            }
            if src == 0 && (0..n).any(|v| dists[v] == -1) {
                return Err(MetricError::InvalidTree {
                    reason: "graph is disconnected".to_string(),
                });
            }
        }

        let tree = Self {
            n,
            edges,
            adj,
            dists,
            next_hop,
            edge_lookup,
        };
        tree.validate()?;
        Ok(tree)
    }

    /// Constructs a weighted star with center `0` and leaves `1..=weights.len()`.
    pub fn star(weights: &[Distance]) -> Result<Self, MetricError> {
        let n = weights.len() + 1;
        let edges = weights
            .iter()
            .enumerate()
            .map(|(i, &w)| (0, i + 1, w))
            .collect();
        Self::new(n, edges)
    }

    /// Constructs a weighted path `0 - 1 - ... - weights.len()`.
    pub fn path(weights: &[Distance]) -> Result<Self, MetricError> {
        let n = weights.len() + 1;
        let edges = weights
            .iter()
            .enumerate()
            .map(|(i, &w)| (i, i + 1, w))
            .collect();
        Self::new(n, edges)
    }

    /// Returns the canonical undirected edge list `(u, v, weight)`.
    pub fn edges(&self) -> &[(VertexId, VertexId, Distance)] {
        &self.edges
    }

    /// Returns the first vertex after `u` on the unique simple path to `v` (or `u` if `u == v`).
    #[inline]
    pub fn next_hop(&self, u: VertexId, v: VertexId) -> VertexId {
        self.next_hop[u * self.n + v]
    }

    /// Returns the exact rational geodesic distance from continuous point `p` to vertex `target`.
    pub fn point_to_vertex_dist(&self, p: TreePoint, target: VertexId) -> Rational {
        match p {
            TreePoint::Vertex(v) => Rational::from_integer(self.dist(v, target)),
            TreePoint::Edge { edge_id, offset } => {
                let (a, b, w) = self.edges[edge_id];
                let d_a = Rational::from_integer(self.dist(a, target)) + offset;
                let d_b = Rational::from_integer(self.dist(b, target))
                    + (Rational::from_integer(w) - offset);
                d_a.min(d_b)
            }
        }
    }

    /// Returns the exact rational geodesic distance between two continuous tree points.
    pub fn point_dist(&self, p: TreePoint, q: TreePoint) -> Rational {
        match (p, q) {
            (TreePoint::Vertex(u), TreePoint::Vertex(v)) => Rational::from_integer(self.dist(u, v)),
            (TreePoint::Edge { .. }, TreePoint::Vertex(v)) => self.point_to_vertex_dist(p, v),
            (TreePoint::Vertex(u), TreePoint::Edge { .. }) => self.point_to_vertex_dist(q, u),
            (
                TreePoint::Edge {
                    edge_id: e1,
                    offset: off1,
                },
                TreePoint::Edge {
                    edge_id: e2,
                    offset: off2,
                },
            ) => {
                if e1 == e2 {
                    return if off1 >= off2 {
                        off1 - off2
                    } else {
                        off2 - off1
                    };
                }
                // In a tree, removing two distinct edges disconnects the graph; the geodesic
                // exits e1 through one endpoint and enters e2 through one endpoint.
                let (a1, b1, w1) = self.edges[e1];
                let (a2, b2, w2) = self.edges[e2];
                let rem1 = Rational::from_integer(w1) - off1;
                let rem2 = Rational::from_integer(w2) - off2;
                let c1 = off1 + Rational::from_integer(self.dist(a1, a2)) + off2;
                let c2 = off1 + Rational::from_integer(self.dist(a1, b2)) + rem2;
                let c3 = rem1 + Rational::from_integer(self.dist(b1, a2)) + off2;
                let c4 = rem1 + Rational::from_integer(self.dist(b1, b2)) + rem2;
                c1.min(c2).min(c3).min(c4)
            }
        }
    }

    /// Returns `true` iff `q` lies strictly on the unique simple path from `p` to `target`
    /// (i.e. `q != p`, `q != Vertex(target)`, and `d(p, q) + d(q, target) == d(p, target)`).
    pub fn is_strictly_between(&self, p: TreePoint, q: TreePoint, target: VertexId) -> bool {
        if q == p || q == TreePoint::Vertex(target) {
            return false;
        }
        self.point_dist(p, q) + self.point_to_vertex_dist(q, target)
            == self.point_to_vertex_dist(p, target)
    }

    /// Distance from `p` (assumed `!= Vertex(target)`) to the next vertex encountered while
    /// moving directly toward `target`.
    pub fn dist_to_next_vertex(&self, p: TreePoint, target: VertexId) -> Rational {
        match p {
            TreePoint::Vertex(u) => {
                debug_assert_ne!(u, target);
                let nxt = self.next_hop(u, target);
                Rational::from_integer(self.dist(u, nxt))
            }
            TreePoint::Edge { edge_id, offset } => {
                let (a, b, w) = self.edges[edge_id];
                if self.dist(a, target) < self.dist(b, target) {
                    offset
                } else {
                    Rational::from_integer(w) - offset
                }
            }
        }
    }

    /// Advances continuous point `p` along the unique path toward `target` by `dt`.
    ///
    /// Precondition: `0 < dt <= dist_to_next_vertex(p, target)` so that the step never
    /// crosses past an intermediate vertex without stopping to re-evaluate collisions.
    pub fn advance_toward(&self, p: TreePoint, target: VertexId, dt: Rational) -> TreePoint {
        debug_assert!(dt > Rational::zero());
        match p {
            TreePoint::Vertex(u) => {
                debug_assert_ne!(u, target);
                let nxt = self.next_hop(u, target);
                let edge_id =
                    self.edge_lookup[u * self.n + nxt].expect("next_hop must be adjacent in tree");
                let (a, b, w) = self.edges[edge_id];
                let w_rat = Rational::from_integer(w);
                debug_assert!(dt <= w_rat);
                if dt == w_rat {
                    TreePoint::Vertex(nxt)
                } else if u == a {
                    debug_assert_eq!(nxt, b);
                    TreePoint::Edge {
                        edge_id,
                        offset: dt,
                    }
                } else {
                    debug_assert_eq!(u, b);
                    debug_assert_eq!(nxt, a);
                    TreePoint::Edge {
                        edge_id,
                        offset: w_rat - dt,
                    }
                }
            }
            TreePoint::Edge { edge_id, offset } => {
                let (a, b, w) = self.edges[edge_id];
                let w_rat = Rational::from_integer(w);
                if self.dist(a, target) < self.dist(b, target) {
                    // Moving toward `a` (decreasing offset).
                    debug_assert!(dt <= offset);
                    let new_off = offset - dt;
                    if new_off.is_zero() {
                        TreePoint::Vertex(a)
                    } else {
                        TreePoint::Edge {
                            edge_id,
                            offset: new_off,
                        }
                    }
                } else {
                    // Moving toward `b` (increasing offset).
                    debug_assert!(offset + dt <= w_rat);
                    let new_off = offset + dt;
                    if new_off == w_rat {
                        TreePoint::Vertex(b)
                    } else {
                        TreePoint::Edge {
                            edge_id,
                            offset: new_off,
                        }
                    }
                }
            }
        }
    }

    /// Prunes unused leaf vertices and contracts unused degree-2 vertices, preserving exact
    /// distances between all active vertices while keeping the result a valid `TreeMetric`.
    pub fn contract_unused(
        &self,
        active: &[bool],
    ) -> Result<(Self, Vec<Option<VertexId>>), MetricError> {
        let mut present = vec![true; self.n];
        let mut adj: Vec<Vec<(VertexId, Distance)>> = self
            .adj
            .iter()
            .map(|nbrs| nbrs.iter().map(|&(v, w, _)| (v, w)).collect())
            .collect();

        loop {
            let mut changed = false;
            for u in 0..self.n {
                if !present[u] || active[u] {
                    continue;
                }
                if adj[u].len() == 1 {
                    // Prune unused leaf.
                    let (p, _) = adj[u][0];
                    adj[u].clear();
                    adj[p].retain(|&(x, _)| x != u);
                    present[u] = false;
                    changed = true;
                } else if adj[u].len() == 2 {
                    // Contract unused degree-2 vertex by summing incident edge weights.
                    let (a, wa) = adj[u][0];
                    let (b, wb) = adj[u][1];
                    adj[u].clear();
                    adj[a].retain(|&(x, _)| x != u);
                    adj[b].retain(|&(x, _)| x != u);
                    let w_sum = wa + wb;
                    adj[a].push((b, w_sum));
                    adj[b].push((a, w_sum));
                    present[u] = false;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        let kept: Vec<VertexId> = (0..self.n).filter(|&v| present[v]).collect();
        if kept.is_empty() {
            return Err(MetricError::EmptyMetric);
        }
        let mut remap = vec![None; self.n];
        for (new_id, &old_id) in kept.iter().enumerate() {
            remap[old_id] = Some(new_id);
        }

        let mut new_edges = Vec::new();
        for &u in &kept {
            let nu = remap[u].expect("kept vertex must have remap");
            for &(v, w) in &adj[u] {
                if u < v {
                    let nv = remap[v].expect("adjacent vertex must be present");
                    new_edges.push((nu, nv, w));
                }
            }
        }

        Ok((Self::new(kept.len(), new_edges)?, remap))
    }
}

impl Metric for TreeMetric {
    fn num_vertices(&self) -> usize {
        self.n
    }

    #[inline]
    fn dist(&self, u: VertexId, v: VertexId) -> Distance {
        self.dists[u * self.n + v]
    }

    fn kind(&self) -> &'static str {
        "tree"
    }

    fn label(&self) -> String {
        let edge_str: Vec<String> = self
            .edges
            .iter()
            .map(|(u, v, w)| format!("{u}-{v}x{w}"))
            .collect();
        format!("tree_n{}_{}", self.n, edge_str.join("_"))
    }
}
