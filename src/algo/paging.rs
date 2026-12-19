//! Paging validation baselines: FIFO (exhibits Belady's anomaly) and LRU (anomaly-free).
//!
//! Follows the exact initial-configuration rules in PLAN.md §3.3:
//! - **Co-located at `o`:** Slot `0` starts occupied at `o` with timestamp `0`;
//!   slots `1..k-1` start empty (physically at `o`). On a miss, the lowest-index
//!   empty slot is filled first; once full, evict by oldest insertion (FIFO) or
//!   least recent request (LRU), breaking ties by lowest server index.
//! - **Distinct Nested:** Cache starts full with `initial[0..k]` in index order
//!   (slot `0` oldest, slot `k-1` newest; in $S_{k+1}^{(0)}$, extra slot `k` is newest).

use crate::algo::{AlgoStateKey, InitMode, KServerAlgo};
use crate::metric::{Distance, Metric, MetricSpace, VertexId};

/// Shared paging cache state parameterized by eviction timestamp update policy.
#[derive(Debug, Clone)]
struct PagingState {
    positions: Vec<VertexId>,
    occupied: Vec<bool>,
    timestamps: Vec<u64>,
    next_tick: u64,
}

impl PagingState {
    fn new(initial: &[VertexId], mode: InitMode) -> Self {
        let k = initial.len();
        match mode {
            InitMode::Colocated => {
                let mut occupied = vec![false; k];
                if k > 0 {
                    occupied[0] = true;
                }
                Self {
                    positions: initial.to_vec(),
                    occupied,
                    timestamps: vec![0; k],
                    next_tick: 1,
                }
            }
            InitMode::DistinctNested => Self {
                positions: initial.to_vec(),
                occupied: vec![true; k],
                timestamps: (0..k as u64).collect(),
                next_tick: k as u64,
            },
        }
    }

    fn serve(&mut self, metric: &MetricSpace, req: VertexId, update_on_hit: bool) -> Distance {
        // Lazy hit check over occupied cache slots.
        for i in 0..self.positions.len() {
            if self.occupied[i] && self.positions[i] == req {
                if update_on_hit {
                    self.timestamps[i] = self.next_tick;
                    self.next_tick += 1;
                }
                return 0;
            }
        }

        // Miss: fill lowest-index empty slot if available.
        if let Some(empty_idx) = self.occupied.iter().position(|&occ| !occ) {
            let old = self.positions[empty_idx];
            self.positions[empty_idx] = req;
            self.occupied[empty_idx] = true;
            self.timestamps[empty_idx] = self.next_tick;
            self.next_tick += 1;
            return metric.dist(old, req);
        }

        // Cache full: evict minimum (timestamp, server_index).
        let victim = (0..self.positions.len())
            .min_by_key(|&i| (self.timestamps[i], i))
            .expect("k >= 1 required");
        let old = self.positions[victim];
        self.positions[victim] = req;
        self.timestamps[victim] = self.next_tick;
        self.next_tick += 1;
        metric.dist(old, req)
    }

    /// Canonicalizes the cache into queue order (oldest -> newest occupied pages, followed by
    /// any remaining empty slots). Since timestamps are strictly increasing on every insertion or
    /// LRU refresh, eviction behavior depends solely on queue order, collapsing $k!$ equivalent
    /// slot permutations.
    fn canonical_state(&self) -> AlgoStateKey {
        let k = self.positions.len();
        let mut occupied_indices: Vec<usize> = (0..k).filter(|&i| self.occupied[i]).collect();
        occupied_indices.sort_by_key(|&i| (self.timestamps[i], i));
        let mut entries = Vec::with_capacity(k);
        for (rank, &slot) in occupied_indices.iter().enumerate() {
            entries.push((self.positions[slot], true, rank));
        }
        for i in 0..k {
            if !self.occupied[i] {
                entries.push((self.positions[i], false, 0));
            }
        }
        AlgoStateKey::Paging(entries)
    }

    /// Returns `(slot_idx, vertex, occupied, timestamp)` for every cache slot.
    fn slot_states(&self) -> Vec<(usize, VertexId, bool, u64)> {
        (0..self.positions.len())
            .map(|i| (i, self.positions[i], self.occupied[i], self.timestamps[i]))
            .collect()
    }
}

/// First-In, First-Out (FIFO) paging algorithm.
#[derive(Debug, Clone)]
pub struct FifoAlgo {
    state: PagingState,
}

impl FifoAlgo {
    /// Constructs a FIFO instance from initial server positions and initialization regime.
    pub fn new(initial: &[VertexId], mode: InitMode) -> Self {
        Self {
            state: PagingState::new(initial, mode),
        }
    }

    /// Returns `(slot_idx, vertex, occupied, timestamp)` for every cache slot.
    pub fn slot_states(&self) -> Vec<(usize, VertexId, bool, u64)> {
        self.state.slot_states()
    }
}

impl KServerAlgo for FifoAlgo {
    fn name(&self) -> &'static str {
        "fifo"
    }

    fn servers(&self) -> Vec<VertexId> {
        self.state.positions.clone()
    }

    fn serve(&mut self, metric: &MetricSpace, req: VertexId) -> Distance {
        self.state.serve(metric, req, false)
    }

    fn canonical_state(&self) -> AlgoStateKey {
        self.state.canonical_state()
    }
}

/// Least Recently Used (LRU) paging algorithm.
#[derive(Debug, Clone)]
pub struct LruAlgo {
    state: PagingState,
}

impl LruAlgo {
    /// Constructs an LRU instance from initial server positions and initialization regime.
    pub fn new(initial: &[VertexId], mode: InitMode) -> Self {
        Self {
            state: PagingState::new(initial, mode),
        }
    }

    /// Returns `(slot_idx, vertex, occupied, timestamp)` for every cache slot.
    pub fn slot_states(&self) -> Vec<(usize, VertexId, bool, u64)> {
        self.state.slot_states()
    }
}

impl KServerAlgo for LruAlgo {
    fn name(&self) -> &'static str {
        "lru"
    }

    fn servers(&self) -> Vec<VertexId> {
        self.state.positions.clone()
    }

    fn serve(&mut self, metric: &MetricSpace, req: VertexId) -> Distance {
        self.state.serve(metric, req, true)
    }

    fn canonical_state(&self) -> AlgoStateKey {
        self.state.canonical_state()
    }
}
