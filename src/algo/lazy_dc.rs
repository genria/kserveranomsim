//! Lazy Double Coverage (LDC) on 1D lines and weighted trees using exact rational virtual positions.
//!
//! Follows the exact edge-case rules in PLAN.md §3.3:
//! 1. Virtual server `i` at `v_i` is **blocked** from `r_t` if another virtual server `j != i`
//!    lies strictly on the unique simple path from `v_i` to `r_t`, OR is co-located (`v_j == v_i`)
//!    with `j < i`.
//! 2. On every request `r_t`, advance all unblocked virtual servers toward `r_t` at equal speed
//!    (re-checking blocking whenever any moving server reaches a branch vertex on a tree) until
//!    some virtual server reaches `r_t` (no-op if `r_t` is already in `V`), selecting the
//!    lowest-index virtual server `i` at `r_t`.
//! 3. For physical servers `S`: if `r_t` is already in `S`, incur cost `0` and do not move any
//!    physical server; otherwise move physical server `i` from `S_i` to `r_t`, incurring `d(S_i, r_t)`.

use num_traits::Zero;

use crate::algo::{AlgoStateKey, KServerAlgo};
use crate::metric::{
    Distance, LineMetric, Metric, MetricSpace, Rational, TreeMetric, TreePoint, VertexId,
};

/// Internal geometry-specific virtual server state for Lazy Double Coverage.
#[derive(Debug, Clone)]
enum VirtualPositions {
    Line(Vec<Rational>),
    Tree(Vec<TreePoint>),
}

/// Lazy Double Coverage algorithm on 1D lines and weighted trees.
#[derive(Debug, Clone)]
pub struct LazyDcAlgo {
    physical: Vec<VertexId>,
    virtual_pos: VirtualPositions,
}

impl LazyDcAlgo {
    /// Constructs a Lazy DC instance on a `Line` or `Tree` metric with both physical and
    /// virtual servers initialized at `initial`.
    pub fn new(metric: &MetricSpace, initial: &[VertexId]) -> Result<Self, String> {
        let virtual_pos = match metric {
            MetricSpace::Line(line) => VirtualPositions::Line(
                initial
                    .iter()
                    .map(|&v| Rational::from_integer(line.coord(v)))
                    .collect(),
            ),
            MetricSpace::Tree(_) => {
                VirtualPositions::Tree(initial.iter().copied().map(TreePoint::Vertex).collect())
            }
            other => {
                return Err(format!(
                    "lazy-dc is only defined on line and tree metrics, got '{}'",
                    other.kind()
                ));
            }
        };
        Ok(Self {
            physical: initial.to_vec(),
            virtual_pos,
        })
    }

    /// Constructs a 1D-line Lazy DC instance with explicit exact rational virtual positions
    /// (useful for unit-testing fractional midpoints and tie-breaking).
    pub fn with_line_virtual(physical: Vec<VertexId>, virtual_coords: Vec<Rational>) -> Self {
        assert_eq!(physical.len(), virtual_coords.len());
        Self {
            physical,
            virtual_pos: VirtualPositions::Line(virtual_coords),
        }
    }

    /// Constructs a tree Lazy DC instance with explicit exact rational `TreePoint` virtual positions.
    pub fn with_tree_virtual(physical: Vec<VertexId>, virtual_points: Vec<TreePoint>) -> Self {
        assert_eq!(physical.len(), virtual_points.len());
        Self {
            physical,
            virtual_pos: VirtualPositions::Tree(virtual_points),
        }
    }

    /// Returns the exact rational virtual coordinates when running on a 1D line.
    pub fn line_virtual_positions(&self) -> Option<&[Rational]> {
        match &self.virtual_pos {
            VirtualPositions::Line(v) => Some(v),
            VirtualPositions::Tree(_) => None,
        }
    }

    /// Returns the exact `TreePoint` virtual positions when running on a tree.
    pub fn tree_virtual_positions(&self) -> Option<&[TreePoint]> {
        match &self.virtual_pos {
            VirtualPositions::Tree(v) => Some(v),
            VirtualPositions::Line(_) => None,
        }
    }

    /// Performs the virtual-server Double Coverage step on a 1D line and returns the
    /// lowest-index virtual server now at `req`.
    fn update_virtual_line(vpos: &mut [Rational], line: &LineMetric, req: VertexId) -> usize {
        let r = Rational::from_integer(line.coord(req));

        // No-op if a virtual server is already at `r`; select lowest index.
        if let Some(idx) = vpos.iter().position(|&x| x == r) {
            return idx;
        }

        // Unblocked left server: closest strictly left of `r`, tie-broken by lowest index
        // (because co-located servers with higher index are blocked by the lowest-index server).
        let left_idx = (0..vpos.len())
            .filter(|&i| vpos[i] < r)
            .min_by(|&a, &b| (r - vpos[a]).cmp(&(r - vpos[b])).then_with(|| a.cmp(&b)));

        // Unblocked right server: closest strictly right of `r`, tie-broken by lowest index.
        let right_idx = (0..vpos.len())
            .filter(|&i| vpos[i] > r)
            .min_by(|&a, &b| (vpos[a] - r).cmp(&(vpos[b] - r)).then_with(|| a.cmp(&b)));

        match (left_idx, right_idx) {
            (Some(li), Some(ri)) => {
                let dl = r - vpos[li];
                let dr = vpos[ri] - r;
                let dt = dl.min(dr);
                vpos[li] += dt;
                vpos[ri] -= dt;
            }
            (Some(li), None) => {
                vpos[li] = r;
            }
            (None, Some(ri)) => {
                vpos[ri] = r;
            }
            (None, None) => unreachable!("k >= 1 guarantees at least one server"),
        }

        vpos.iter()
            .position(|&x| x == r)
            .expect("at least one virtual server must reach req")
    }

    /// Performs the exact event-driven virtual-server Double Coverage step on a weighted tree
    /// and returns the lowest-index virtual server now at `Vertex(req)`.
    fn update_virtual_tree(vpos: &mut [TreePoint], tree: &TreeMetric, req: VertexId) -> usize {
        let target = TreePoint::Vertex(req);
        if let Some(idx) = vpos.iter().position(|&p| p == target) {
            return idx;
        }

        let k = vpos.len();
        let mut unblocked = Vec::with_capacity(k);

        loop {
            unblocked.clear();
            for (i, &pi) in vpos.iter().enumerate() {
                let mut blocked = false;
                for (j, &pj) in vpos.iter().enumerate() {
                    if i == j {
                        continue;
                    }
                    // Co-location rule: lower-index server blocks higher-index server at same point.
                    if pj == pi {
                        if j < i {
                            blocked = true;
                            break;
                        }
                    } else if tree.is_strictly_between(pi, pj, req) {
                        blocked = true;
                        break;
                    }
                }
                if !blocked {
                    unblocked.push(i);
                }
            }

            // Advance all unblocked virtual servers simultaneously by the shortest distance
            // to the next vertex along any unblocked server's path to `req`. Stopping at
            // vertex arrivals catches branch-vertex collisions where two paths merge.
            let dt = unblocked
                .iter()
                .map(|&i| tree.dist_to_next_vertex(vpos[i], req))
                .min()
                .expect("at least one virtual server must be unblocked");
            debug_assert!(dt > Rational::zero());

            for &i in &unblocked {
                vpos[i] = tree.advance_toward(vpos[i], req, dt);
            }

            if let Some(arrived) = vpos.iter().position(|&p| p == target) {
                return arrived;
            }
        }
    }
}

impl KServerAlgo for LazyDcAlgo {
    fn name(&self) -> &'static str {
        "lazy-dc"
    }

    fn servers(&self) -> Vec<VertexId> {
        self.physical.clone()
    }

    fn serve(&mut self, metric: &MetricSpace, req: VertexId) -> Distance {
        let chosen = match (&mut self.virtual_pos, metric) {
            (VirtualPositions::Line(vpos), MetricSpace::Line(line)) => {
                Self::update_virtual_line(vpos, line, req)
            }
            (VirtualPositions::Tree(vpos), MetricSpace::Tree(tree)) => {
                Self::update_virtual_tree(vpos, tree, req)
            }
            _ => panic!("LazyDcAlgo metric geometry mismatch"),
        };

        // Lazy physical movement: only pay if `req` is not already physically covered.
        if self.physical.contains(&req) {
            return 0;
        }
        let cost = metric.dist(self.physical[chosen], req);
        self.physical[chosen] = req;
        cost
    }

    fn canonical_state(&self) -> AlgoStateKey {
        match &self.virtual_pos {
            VirtualPositions::Line(v) => AlgoStateKey::LazyDcLine {
                physical: self.physical.clone(),
                virtual_pos: v.clone(),
            },
            VirtualPositions::Tree(v) => AlgoStateKey::LazyDcTree {
                physical: self.physical.clone(),
                virtual_pos: v.clone(),
            },
        }
    }
}
