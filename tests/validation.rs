//! Validation and unit tests for metric axioms, paging baselines, OPT invariants,
//! and all v1 $k$-server algorithms (Greedy, Lazy DC, Balance, WFA, Harmonic).

use k_server_anomalies::algo::opt::enumerate_multisets;
use k_server_anomalies::algo::{
    AlgorithmKind, BalanceAlgo, GreedyAlgo, HarmonicAlgo, InitMode, InitialConfigPair, KServerAlgo,
    LazyDcAlgo, WfaAlgo, check_opt_monotonicity, evaluate_sequence, min_cost_matching,
};
use k_server_anomalies::metric::{
    Distance, GeneralMetric, LineMetric, Metric, MetricError, MetricSpace, Rational, TreeMetric,
    TreePoint, UniformMetric,
};
use k_server_anomalies::report::{
    detect_cycle, evaluate_hit, finalize_witness, minimize_witness, tag_tie_breaking,
};
use k_server_anomalies::search::TieBreakTag;
use k_server_anomalies::search::exact::{ExactSearchConfig, exact_bfs_search};
use k_server_anomalies::search::heuristic::{
    HeuristicSearchConfig, MetricFamily, heuristic_search,
};
use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::One;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

#[test]
fn metric_axioms_valid_spaces() {
    let u = UniformMetric::new(5).unwrap();
    assert!(u.validate().is_ok());
    assert_eq!(u.diameter(), 1);
    assert_eq!(u.dist(0, 0), 0);
    assert_eq!(u.dist(1, 4), 1);

    let line = LineMetric::new(vec![0, 2, 5, 11]).unwrap();
    assert!(line.validate().is_ok());
    assert_eq!(line.diameter(), 11);
    assert_eq!(line.dist(1, 3), 9);

    let star = TreeMetric::star(&[2, 5, 7]).unwrap();
    assert!(star.validate().is_ok());
    assert_eq!(star.diameter(), 12);
    assert_eq!(star.dist(1, 3), 9);
    assert_eq!(star.next_hop(1, 3), 0);
    assert_eq!(star.next_hop(0, 3), 3);

    let c5 = GeneralMetric::cycle(5).unwrap();
    assert!(c5.validate().is_ok());
    assert_eq!(c5.diameter(), 2);
    assert_eq!(c5.dist(0, 3), 2);
}

#[test]
fn metric_axioms_reject_invalid_inputs() {
    assert_eq!(UniformMetric::new(0), Err(MetricError::EmptyMetric));
    assert_eq!(LineMetric::new(vec![]), Err(MetricError::EmptyMetric));

    assert!(matches!(
        LineMetric::new(vec![1, 2, 3]),
        Err(MetricError::InvalidLineCoordinates { .. })
    ));
    assert!(matches!(
        LineMetric::new(vec![0, 2, 2]),
        Err(MetricError::InvalidLineCoordinates { .. })
    ));

    assert!(matches!(
        TreeMetric::new(3, vec![(0, 1, 1)]),
        Err(MetricError::InvalidTree { .. })
    ));
    assert!(matches!(
        TreeMetric::new(4, vec![(0, 1, 1), (1, 2, 1), (0, 2, 1)]),
        Err(MetricError::InvalidTree { .. })
    ));

    assert!(matches!(
        GeneralMetric::from_matrix(vec![vec![1, 1], vec![1, 0]]),
        Err(MetricError::NonZeroDiagonal { .. })
    ));
    assert!(matches!(
        GeneralMetric::from_matrix(vec![vec![0, 0], vec![0, 0]]),
        Err(MetricError::ZeroOffDiagonal { .. })
    ));
    assert!(matches!(
        GeneralMetric::from_matrix(vec![vec![0, 1], vec![2, 0]]),
        Err(MetricError::Asymmetric { .. })
    ));
    assert!(matches!(
        GeneralMetric::from_matrix(vec![vec![0, 1, 5], vec![1, 0, 1], vec![5, 1, 0]]),
        Err(MetricError::TriangleViolation { .. })
    ));

    let closed =
        GeneralMetric::from_matrix_closed(vec![vec![0, 1, 5], vec![1, 0, 1], vec![5, 1, 0]])
            .unwrap();
    assert_eq!(closed.dist(0, 2), 2);
}

#[test]
fn tree_continuous_geometry_and_contraction() {
    let star = TreeMetric::star(&[3, 4, 5]).unwrap();
    let p_mid = TreePoint::Edge {
        edge_id: 0,
        offset: Rational::new(3, 2),
    };
    let q_mid = TreePoint::Edge {
        edge_id: 1,
        offset: Rational::new(1, 1),
    };
    assert_eq!(star.point_dist(p_mid, q_mid), Rational::new(5, 2));
    assert!(star.is_strictly_between(TreePoint::Vertex(1), TreePoint::Vertex(0), 2));
    assert!(!star.is_strictly_between(TreePoint::Vertex(1), TreePoint::Vertex(3), 2));

    let advanced = star.advance_toward(TreePoint::Vertex(1), 3, Rational::from_integer(2));
    assert_eq!(
        advanced,
        TreePoint::Edge {
            edge_id: 0,
            offset: Rational::from_integer(1),
        }
    );

    let (reduced, remap) = star.contract_unused(&[false, true, true, false]).unwrap();
    assert_eq!(reduced.num_vertices(), 2);
    assert_eq!(reduced.dist(remap[1].unwrap(), remap[2].unwrap()), 7);
}

#[test]
fn metric_perturbation_and_spec_roundtrip() {
    let mut rng = StdRng::seed_from_u64(42);
    let spaces = vec![
        MetricSpace::Uniform(UniformMetric::new(4).unwrap()),
        MetricSpace::Line(LineMetric::new(vec![0, 2, 7, 10]).unwrap()),
        MetricSpace::Tree(TreeMetric::star(&[2, 3, 4]).unwrap()),
        MetricSpace::General(GeneralMetric::cycle(4).unwrap()),
    ];

    for space in spaces {
        let spec = space.to_spec();
        let rebuilt = MetricSpace::from_spec(&spec).unwrap();
        assert_eq!(space, rebuilt);

        let perturbed = space.perturb_scaled(100, &mut rng).unwrap();
        assert!(perturbed.validate().is_ok());
    }
}

#[test]
fn fifo_rediscovers_belady_anomaly() {
    let metric = MetricSpace::Uniform(UniformMetric::new(5).unwrap());
    let init = InitialConfigPair::colocated(3, 0);

    // Classic Belady 12-request witness: cost 9 -> 10, rho = 10/9.
    let classic_seq = vec![1, 2, 3, 4, 1, 2, 0, 1, 2, 3, 4, 0];
    let (eval, trace) = evaluate_sequence(AlgorithmKind::Fifo, &metric, &init, &classic_seq, true)
        .expect("fifo evaluation should succeed");
    assert_eq!(eval.cost_k, BigRational::from_integer(BigInt::from(9)));
    assert_eq!(eval.cost_k1, BigRational::from_integer(BigInt::from(10)));
    assert_eq!(eval.ratio, Some(BigRational::new(10.into(), 9.into())));
    assert_eq!(trace.len(), 12);
    assert_eq!(trace[0].servers_k, vec![0, 1, 0]);
    assert_eq!(trace[0].servers_k1, vec![0, 1, 0, 0]);

    let cfg = ExactSearchConfig {
        max_len: 14,
        stop_at_first_anomaly_len: true,
        ..Default::default()
    };
    let outcome = exact_bfs_search(AlgorithmKind::Fifo, &metric, &init, &cfg).unwrap();
    let hit = outcome
        .best_anomaly
        .expect("exact search must discover a FIFO Belady anomaly for k=3 -> 4");
    assert!(hit.eval.is_anomaly());
    assert!(hit.sequence.len() <= 12);

    let init_dn = InitialConfigPair::distinct_nested(vec![0, 1, 2], 3);
    let outcome_dn = exact_bfs_search(AlgorithmKind::Fifo, &metric, &init_dn, &cfg).unwrap();
    let hit_dn = outcome_dn
        .best_anomaly
        .expect("exact search must discover a FIFO anomaly under distinct nested init");
    assert!(hit_dn.eval.is_anomaly());
}

#[test]
fn lru_reports_zero_anomalies_across_tier1() {
    let cfg = ExactSearchConfig {
        max_len: 14,
        stop_at_first_anomaly_len: true,
        ..Default::default()
    };

    for n in [3, 4, 5] {
        let metric = MetricSpace::Uniform(UniformMetric::new(n).unwrap());
        for k in [1, 2, 3] {
            if k + 1 > n {
                continue;
            }
            let init_co = InitialConfigPair::colocated(k, 0);
            let out_co = exact_bfs_search(AlgorithmKind::Lru, &metric, &init_co, &cfg).unwrap();
            assert!(
                out_co.best_anomaly.is_none(),
                "LRU must never exhibit an anomaly (n={n}, k={k}, colocated)"
            );

            let init_dn = InitialConfigPair::distinct_nested((0..k).collect(), k);
            let out_dn = exact_bfs_search(AlgorithmKind::Lru, &metric, &init_dn, &cfg).unwrap();
            assert!(
                out_dn.best_anomaly.is_none(),
                "LRU must never exhibit an anomaly (n={n}, k={k}, distinct_nested)"
            );
        }
    }
}

#[test]
fn offline_opt_monotonicity_invariant() {
    let mut rng = StdRng::seed_from_u64(1337);
    let metrics = vec![
        MetricSpace::Uniform(UniformMetric::new(5).unwrap()),
        MetricSpace::Line(LineMetric::new(vec![0, 1, 4, 9, 15]).unwrap()),
        MetricSpace::Tree(TreeMetric::star(&[2, 5, 3, 7]).unwrap()),
        MetricSpace::General(GeneralMetric::weighted_cycle(&[1, 3, 2, 5, 4]).unwrap()),
    ];

    for metric in &metrics {
        let n = metric.num_vertices();
        for k in [1, 2, 3] {
            let configs = vec![
                InitialConfigPair::colocated(k, 0),
                InitialConfigPair::colocated(k, n / 2),
                InitialConfigPair::distinct_nested((0..k).collect(), k),
            ];
            for init in configs {
                for _ in 0..25 {
                    let len = rng.gen_range(5..=14);
                    let seq: Vec<usize> = (0..len).map(|_| rng.gen_range(0..n)).collect();
                    let res = check_opt_monotonicity(metric, &init, &seq);
                    assert!(
                        res.is_ok(),
                        "OPT monotonicity violated on {} (k={}, mode={}): {:?}",
                        metric.label(),
                        k,
                        init.mode,
                        res
                    );
                }
            }
        }
    }
}

#[test]
fn greedy_exact_behavior_and_tie_breaking() {
    // Line coordinates: 0, 2, 4 -> vertex 1 is equidistant from 0 and 2.
    let line = MetricSpace::Line(LineMetric::new(vec![0, 2, 4]).unwrap());
    let mut greedy = GreedyAlgo::new(&[0, 2]);
    // Request 1: both server 0 (at 0) and server 1 (at 2) have dist 2; lowest index 0 moves.
    assert_eq!(greedy.serve(&line, 1), 2);
    assert_eq!(greedy.servers(), vec![1, 2]);
    // Lazy hit at 1: cost 0.
    assert_eq!(greedy.serve(&line, 1), 0);
    assert_eq!(greedy.servers(), vec![1, 2]);
    // Request 0: server 0 at 1 (dist 2) vs server 1 at 2 (dist 4) -> server 0 moves.
    assert_eq!(greedy.serve(&line, 0), 2);
    assert_eq!(greedy.servers(), vec![0, 2]);
}

#[test]
fn lazy_dc_rational_midpoints_and_blocking_rules() {
    // 1. 1D line rational midpoint tie-breaking & lazy physical coverage.
    let line = MetricSpace::Line(LineMetric::new(vec![0, 2, 4]).unwrap());
    // Virtual servers at exact rationals 1/2 and 7/2; request at vertex 1 (coord 2).
    // Both are at exact distance 3/2, so both arrive at 2 simultaneously; lowest index 0 wins.
    let mut ldc_rat =
        LazyDcAlgo::with_line_virtual(vec![0, 2], vec![Rational::new(1, 2), Rational::new(7, 2)]);
    assert_eq!(ldc_rat.serve(&line, 1), 2); // physical server 0 moves 0 -> 1 (dist 2)
    assert_eq!(ldc_rat.servers(), vec![1, 2]);
    assert_eq!(
        ldc_rat.line_virtual_positions().unwrap(),
        &[Rational::from_integer(2), Rational::from_integer(2)]
    );

    // Co-located virtual servers at coord 2: request at vertex 2 (coord 4).
    // Server 1 is blocked by server 0 (co-located with 0 < 1), so ONLY server 0 moves to 4.
    // Physical server 1 is ALREADY at vertex 2 -> lazy physical cost = 0 and physical stays [1, 2]!
    assert_eq!(ldc_rat.serve(&line, 2), 0);
    assert_eq!(ldc_rat.servers(), vec![1, 2]);
    assert_eq!(
        ldc_rat.line_virtual_positions().unwrap(),
        &[Rational::from_integer(4), Rational::from_integer(2)]
    );

    // 2. Tree branch-vertex collision test on a star: center 0, leaves 1 (w=2), 2 (w=2), 3 (w=5).
    let star = MetricSpace::Tree(TreeMetric::star(&[2, 2, 5]).unwrap());
    let mut ldc_star = LazyDcAlgo::new(&star, &[1, 2]).unwrap();
    // Request at leaf 3: both virtual servers advance by 2 and collide at center 0.
    // At center 0, server 1 becomes blocked by server 0 (0 < 1), so only server 0 continues to leaf 3.
    assert_eq!(ldc_star.serve(&star, 3), 7); // physical server 0 moves leaf 1 -> leaf 3 (dist 2+5=7)
    assert_eq!(ldc_star.servers(), vec![3, 2]);
    assert_eq!(
        ldc_star.tree_virtual_positions().unwrap(),
        &[TreePoint::Vertex(3), TreePoint::Vertex(0)]
    );

    // 3. Exact equivalence between 1D LineMetric and isomorphic path TreeMetric.
    let line_m = MetricSpace::Line(LineMetric::new(vec![0, 2, 5, 11, 14]).unwrap());
    let path_m = MetricSpace::Tree(TreeMetric::path(&[2, 3, 6, 3]).unwrap());
    let mut rng = StdRng::seed_from_u64(99);
    for init in [vec![0, 0, 0], vec![0, 2, 4], vec![1, 1, 3]] {
        let mut a_line = LazyDcAlgo::new(&line_m, &init).unwrap();
        let mut a_tree = LazyDcAlgo::new(&path_m, &init).unwrap();
        for _ in 0..40 {
            let req = rng.gen_range(0..5);
            let c_line = a_line.serve(&line_m, req);
            let c_tree = a_tree.serve(&path_m, req);
            assert_eq!(c_line, c_tree);
            assert_eq!(a_line.servers(), a_tree.servers());
        }
    }
}

#[test]
fn balance_alpha_hand_checked_costs() {
    // Line coords: 0, 1, 5. Servers start at [0, 1] (coords 0 and 1).
    let line = MetricSpace::Line(LineMetric::new(vec![0, 1, 5]).unwrap());

    // Request 2 (coord 5):
    //   s0: c=0, d=5; s1: c=0, d=4 -> both alpha=1 and alpha=2 pick server 1 (cost 4, c=[0, 4], pos=[0, 2]).
    // Next request 1 (coord 1):
    //   s0 at 0: d=1; s1 at 2 (coord 5): d=4
    //   alpha=1: s0 -> 0 + 1 = 1, s1 -> 4 + 4 = 8 => s0 moves (cost 1, c=[1, 4], pos=[1, 2]).
    // Now test a case where alpha=1 and alpha=2 diverge:
    // Start at [0, 1] on line [0, 3, 5] after s1 already has cumulative cost 4? Let's build from scratch:
    // Line [0, 2, 5, 6]: start [0, 1] (coords 0, 2).
    // Req 2 (coord 5): s0 d=5, s1 d=3 -> s1 moves to 2 (c=[0, 3], pos=[0, 2]).
    // Req 3 (coord 6):
    //   s0 at 0: c=0, d=6 -> score(alpha=1) = 6, score(alpha=2) = 12
    //   s1 at 2 (coord 5): c=3, d=1 -> score(alpha=1) = 4, score(alpha=2) = 5 -> both pick s1 (c=[0, 4], pos=[0, 3]).
    // Req 2 (coord 5):
    //   s0 at 0: c=0, d=5 -> score(alpha=1) = 5, score(alpha=2) = 10
    //   s1 at 3 (coord 6): c=4, d=1 -> score(alpha=1) = 5 (tie! lowest index 0 wins!), score(alpha=2) = 6 (s1 wins!)
    let line2 = MetricSpace::Line(LineMetric::new(vec![0, 2, 5, 6]).unwrap());
    let mut b1 = BalanceAlgo::new(&[0, 1], Rational::from_integer(1));
    let mut b2 = BalanceAlgo::new(&[0, 1], Rational::from_integer(2));

    assert_eq!(b1.serve(&line2, 2), 3);
    assert_eq!(b2.serve(&line2, 2), 3);
    assert_eq!(b1.serve(&line2, 3), 1);
    assert_eq!(b2.serve(&line2, 3), 1);

    // Divergence on request 2:
    assert_eq!(b1.serve(&line2, 2), 5); // alpha=1 tie (5 == 5) broken to server 0!
    assert_eq!(b1.servers(), vec![2, 3]);
    assert_eq!(b1.cumulative_costs(), &[5, 4]);

    assert_eq!(b2.serve(&line2, 2), 1); // alpha=2 picks server 1 (6 < 10)!
    assert_eq!(b2.servers(), vec![0, 2]);
    assert_eq!(b2.cumulative_costs(), &[0, 5]);

    // Sanity check on first line as well.
    let mut b_simple = BalanceAlgo::new(&[0, 1], Rational::from_integer(1));
    assert_eq!(b_simple.serve(&line, 2), 4);
    assert_eq!(b_simple.serve(&line, 2), 0); // lazy hit
}

#[test]
fn wfa_matches_naive_matching_definition() {
    let metric = MetricSpace::General(GeneralMetric::weighted_cycle(&[2, 5, 3, 4]).unwrap());
    let initial = vec![0, 2];
    let mut wfa = WfaAlgo::new(&metric, &initial);

    // Naive O(|C|^2) work function table for cross-verification.
    let states = enumerate_multisets(metric.num_vertices(), initial.len());
    let mut naive_wf: Vec<Distance> = states
        .iter()
        .map(|st| min_cost_matching(&metric, &initial, st))
        .collect();

    let seq = [1, 3, 0, 2, 1, 0, 3, 2];
    for &req in &seq {
        wfa.serve(&metric, req);

        // Naive update: w_t(X) = min_{Y: req in Y} (w_{t-1}(Y) + matching(Y, X)).
        let mut next_naive = vec![Distance::MAX; states.len()];
        for (xi, x) in states.iter().enumerate() {
            for (yi, y) in states.iter().enumerate() {
                if y.binary_search(&req).is_ok() {
                    let cand = naive_wf[yi] + min_cost_matching(&metric, y, x);
                    if cand < next_naive[xi] {
                        next_naive[xi] = cand;
                    }
                }
            }
        }
        naive_wf = next_naive;

        for (st, &expected_w) in states.iter().zip(naive_wf.iter()) {
            assert_eq!(
                wfa.work_value(st),
                expected_w,
                "WFA mismatch on state {st:?}"
            );
        }
    }
}

#[test]
fn harmonic_exact_bigrational_expected_costs() {
    // Line coords: 0, 1, 3. Initial servers at [0, 2] (coords 0 and 3).
    // Request 1 (coord 1): d(0, 1) = 1, d(2, 1) = 2.
    //   weights: w0 = 1/1, w1 = 1/2, sum = 3/2.
    //   p(move s0) = (1) / (3/2) = 2/3 -> state [1, 2], step cost 1.
    //   p(move s1) = (1/2) / (3/2) = 1/3 -> state [0, 1], step cost 2.
    //   E[step_cost_1] = (2/3)*1 + (1/3)*2 = 4/3.
    // Request 0 (coord 0):
    //   From [0, 1] (prob 1/3): hit! cost 0 -> [0, 1].
    //   From [1, 2] (prob 2/3): d(1, 0)=1, d(2, 0)=3 -> w_sum = 1 + 1/3 = 4/3.
    //     cond E[cost] = 2 / (4/3) = 3/2.
    //     contribution to E[step_cost_2] = (2/3) * (3/2) = 1.
    //     p(move 1->0) = (2/3)*(3/4) = 1/2 -> [0, 2].
    //     p(move 2->0) = (2/3)*(1/4) = 1/6 -> [0, 1].
    //   Final distribution: [0, 1] with prob 1/3 + 1/6 = 1/2; [0, 2] with prob 1/2.
    let line = MetricSpace::Line(LineMetric::new(vec![0, 1, 3]).unwrap());
    let mut harmonic = HarmonicAlgo::new(&[0, 2]);

    let c1 = harmonic.serve(&line, 1);
    assert_eq!(c1, BigRational::new(4.into(), 3.into()));

    let c2 = harmonic.serve(&line, 0);
    assert_eq!(c2, BigRational::one());

    let dist = harmonic.distribution();
    assert_eq!(
        dist.get(&vec![0, 1]),
        Some(&BigRational::new(1.into(), 2.into()))
    );
    assert_eq!(
        dist.get(&vec![0, 2]),
        Some(&BigRational::new(1.into(), 2.into()))
    );
    let total_prob: BigRational = dist.values().cloned().sum();
    assert_eq!(total_prob, BigRational::one());

    // Exact Tier 1 BFS for Harmonic executes cleanly.
    let init = InitialConfigPair::colocated(1, 0);
    let cfg = ExactSearchConfig {
        max_len: 4,
        stop_at_first_anomaly_len: true,
        ..Default::default()
    };
    let out = exact_bfs_search(AlgorithmKind::Harmonic, &line, &init, &cfg).unwrap();
    assert!(out.states_evaluated > 0);
}

#[test]
fn post_discovery_minimization_tagging_and_cycles() {
    // 1. Minimization drops redundant requests and unused vertices.
    // Uniform metric with 6 vertices, but classic Belady anomaly only uses {0..4}, plus padded no-ops.
    let metric = MetricSpace::Uniform(UniformMetric::new(6).unwrap());
    let init = InitialConfigPair::colocated(3, 0);
    let padded_seq = vec![0, 1, 1, 2, 3, 4, 1, 2, 0, 1, 2, 3, 4, 0, 0];
    let hit = evaluate_hit(AlgorithmKind::Fifo, metric, init, padded_seq).unwrap();
    assert!(hit.eval.is_anomaly());

    let minimized = minimize_witness(&hit).unwrap();
    assert!(minimized.eval.is_anomaly());
    assert!(minimized.sequence.len() < hit.sequence.len());
    assert_eq!(minimized.metric.num_vertices(), 5);

    // FIFO Belady anomaly does not rely on metric distance ties -> Strict.
    let tag = tag_tie_breaking(&minimized, 42, 8).unwrap();
    assert_eq!(tag, TieBreakTag::Strict);

    // Finalize witness produces canonical fields.
    let witness = finalize_witness("fifo_test_001".to_string(), &hit, 42).unwrap();
    assert_eq!(witness.algorithm, "fifo");
    assert_eq!(witness.tie_break_tag, TieBreakTag::Strict);
    assert_eq!(witness.trace.len(), witness.sequence.len());

    // 2. Hand-constructed Greedy tie-dependent cyclic anomaly on 1D line [0, 2, 3, 4, 6]:
    // k=2 starts at [0, 4], k+1=3 starts at [0, 4, 2].
    // Sequence [1, 3, 4] breaks S_k subset S_{k+1} via index-order tie-break at step 2 (cost 4 -> 5),
    // and repeating [3, 4] forms an infinite positive-delta cycle where k=2 pays 0 while k=3 pays +2/step!
    let line = MetricSpace::Line(LineMetric::new(vec![0, 2, 3, 4, 6]).unwrap());
    let g_init = InitialConfigPair::distinct_nested(vec![0, 4], 2);
    let g_hit = evaluate_hit(AlgorithmKind::Greedy, line, g_init, vec![1, 3, 4, 3, 4]).unwrap();
    assert!(g_hit.eval.is_anomaly());
    assert_eq!(
        g_hit.eval.cost_k,
        BigRational::from_integer(BigInt::from(4))
    );
    assert_eq!(
        g_hit.eval.cost_k1,
        BigRational::from_integer(BigInt::from(9))
    );
    assert_eq!(
        tag_tie_breaking(&g_hit, 42, 8).unwrap(),
        TieBreakTag::TieDependent
    );
    assert!(detect_cycle(&g_hit).unwrap());

    let g_min = minimize_witness(&g_hit).unwrap();
    assert!(g_min.eval.is_anomaly());
    assert_eq!(g_min.sequence.len(), 3); // Minimal witness is [1, 3, 4]
}

#[test]
fn tier2_heuristic_search_reproducible_and_discovers_anomaly() {
    let cfg = HeuristicSearchConfig {
        restarts: 12,
        random_samples_per_restart: 50,
        sa_iterations: 200,
        min_len: 4,
        max_len: 16,
        max_weight: 15,
        seed: 2026,
        top_near_misses: 5,
    };

    let out1 = heuristic_search(
        AlgorithmKind::Balance,
        MetricFamily::Line,
        5,
        2,
        InitMode::Colocated,
        &cfg,
    )
    .unwrap();
    let out2 = heuristic_search(
        AlgorithmKind::Balance,
        MetricFamily::Line,
        5,
        2,
        InitMode::Colocated,
        &cfg,
    )
    .unwrap();

    // Bit-for-bit reproducibility across runs with the same seed.
    assert_eq!(out1.states_evaluated, out2.states_evaluated);
    assert_eq!(
        out1.best_anomaly.as_ref().map(|h| &h.sequence),
        out2.best_anomaly.as_ref().map(|h| &h.sequence)
    );
    let hit = out1
        .best_anomaly
        .expect("Tier 2 heuristic search should discover a Balance anomaly on 1D lines");
    assert!(hit.eval.is_anomaly());
}

#[test]
fn reporting_json_markdown_and_svg_outputs() {
    use k_server_anomalies::report::json::{load_witnesses, write_witness};
    use k_server_anomalies::report::markdown::{render_ascii_trace, render_summary_markdown};
    use k_server_anomalies::report::svg::render_trajectory_svg;

    let metric = MetricSpace::Uniform(UniformMetric::new(5).unwrap());
    let init = InitialConfigPair::colocated(3, 0);
    let hit = evaluate_hit(
        AlgorithmKind::Fifo,
        metric,
        init,
        vec![1, 2, 3, 4, 1, 2, 0, 1, 2, 3, 4, 0],
    )
    .unwrap();
    let witness = finalize_witness("fifo_uniform_k3_001".to_string(), &hit, 42).unwrap();

    // JSON write & reload roundtrip in /tmp
    let tmp_dir = std::env::temp_dir().join("kserver_anom_report_test");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let written_path = write_witness(&tmp_dir, &witness).unwrap();
    assert!(written_path.exists());
    let loaded = load_witnesses(&tmp_dir).unwrap();
    assert_eq!(loaded, vec![witness.clone()]);
    let _ = std::fs::remove_dir_all(&tmp_dir);

    // ASCII trace & Markdown summary
    let ascii = render_ascii_trace(&witness);
    assert!(ascii.contains("Delta"));
    assert!(ascii.contains("0/1"));
    let md = render_summary_markdown(std::slice::from_ref(&witness), &[]);
    assert!(md.contains("fifo_uniform_k3_001"));
    assert!(md.contains("trajectories/fifo_uniform_k3_001.svg"));

    // SVG algorithm-trace diagram (FIFO on Uniform K_5)
    let svg = render_trajectory_svg(&witness);
    assert!(svg.starts_with("<svg "));
    assert!(svg.contains("</svg>"));
    assert!(svg.contains("fifo_uniform_k3_001"));
    assert!(svg.contains("K_5 (d=1)"));
    assert!(svg.contains("Queue (old-&gt;new):"));
    assert!(svg.contains("ANOMALY ORIGIN"));
    assert!(svg.contains("Cumulative Cost Progression"));
}

#[test]
fn svg_algorithm_trace_covers_all_metrics_and_algo_states() {
    use k_server_anomalies::report::svg::render_trajectory_svg_checked;

    // 1. Lazy DC on 1D Line: verifies proportional coordinates, virtual diamonds, and anomaly origin.
    let line = MetricSpace::Line(LineMetric::new(vec![0, 11, 13, 27]).unwrap());
    let ldc_init = InitialConfigPair::colocated(1, 3);
    let ldc_hit = evaluate_hit(AlgorithmKind::LazyDc, line, ldc_init, vec![0, 2, 1, 2]).unwrap();
    let ldc_w = finalize_witness("lazy_dc_line_test".to_string(), &ldc_hit, 42).unwrap();
    let ldc_svg = render_trajectory_svg_checked(&ldc_w).unwrap();
    assert!(ldc_svg.contains("1D Line coordinates: [0, 11, 13, 27]"));
    assert!(ldc_svg.contains("virtual v_i"));
    assert!(ldc_svg.contains("V:["));
    assert!(ldc_svg.contains("ANOMALY ORIGIN"));

    // 2. Lazy DC on Weighted Star Tree: verifies tree edge weights and virtual positions.
    let star = MetricSpace::Tree(TreeMetric::star(&[3, 16, 21]).unwrap());
    let star_init = InitialConfigPair::colocated(2, 3);
    let star_hit =
        evaluate_hit(AlgorithmKind::LazyDc, star, star_init, vec![1, 2, 1, 3, 0]).unwrap();
    let star_w = finalize_witness("lazy_dc_tree_test".to_string(), &star_hit, 42).unwrap();
    let star_svg = render_trajectory_svg_checked(&star_w).unwrap();
    assert!(star_svg.contains("Tree edges:"));
    assert!(star_svg.contains("w=21"));
    assert!(star_svg.contains("ANOMALY ORIGIN"));

    // 3. Balance on General Finite Metric: verifies exact distance matrix and cumulative cost scores.
    let gen_metric = MetricSpace::General(
        GeneralMetric::from_matrix(vec![vec![0, 22, 1], vec![22, 0, 22], vec![1, 22, 0]]).unwrap(),
    );
    let bal_init = InitialConfigPair::colocated(1, 1);
    let bal_hit = evaluate_hit(AlgorithmKind::Balance, gen_metric, bal_init, vec![2, 0]).unwrap();
    let bal_w = finalize_witness("balance_general_test".to_string(), &bal_hit, 42).unwrap();
    let bal_svg = render_trajectory_svg_checked(&bal_w).unwrap();
    assert!(bal_svg.contains("Exact distances d(u,v):"));
    assert!(bal_svg.contains("c+1d:"));
    assert!(bal_svg.contains("ANOMALY ORIGIN"));

    // 4. Greedy on a branching tree with positive-Delta cycle: verifies tree layout, tie-break, and cycle badges.
    let g_tree = MetricSpace::Tree(
        TreeMetric::new(5, vec![(0, 1, 11), (1, 2, 11), (1, 3, 8), (3, 4, 19)]).unwrap(),
    );
    let g_init = InitialConfigPair::colocated(2, 3);
    let g_hit = evaluate_hit(
        AlgorithmKind::Greedy,
        g_tree,
        g_init,
        vec![0, 2, 4, 0, 3, 0, 3, 0],
    )
    .unwrap();
    let g_w = finalize_witness("greedy_cycle_test".to_string(), &g_hit, 42).unwrap();
    let g_svg = render_trajectory_svg_checked(&g_w).unwrap();
    assert!(g_svg.contains("d(s,req):"));
    assert!(g_svg.contains("CYCLE"));
    assert!(g_svg.contains("ANOMALY ORIGIN"));

    // 5. WFA on 1D Line: verifies work-function candidate score annotations.
    let wfa_line = MetricSpace::Line(LineMetric::new(vec![0, 1, 4]).unwrap());
    let wfa_init = InitialConfigPair::colocated(1, 2);
    let wfa_hit = evaluate_hit(
        AlgorithmKind::Wfa,
        wfa_line,
        wfa_init,
        vec![0, 1, 0, 1, 0, 1, 0, 1],
    )
    .unwrap();
    let wfa_w = finalize_witness("wfa_line_test".to_string(), &wfa_hit, 42).unwrap();
    let wfa_svg = render_trajectory_svg_checked(&wfa_w).unwrap();
    assert!(wfa_svg.contains("w+d:"));
    assert!(wfa_svg.contains("ANOMALY ORIGIN"));

    // 6. Harmonic on 1D Line: verifies exact probability distribution and marginal occupancy badges.
    let h_line = MetricSpace::Line(LineMetric::new(vec![0, 11, 29]).unwrap());
    let h_init = InitialConfigPair::colocated(1, 2);
    let h_hit = evaluate_hit(AlgorithmKind::Harmonic, h_line, h_init, vec![1, 0]).unwrap();
    let h_w = finalize_witness("harmonic_line_test".to_string(), &h_hit, 42).unwrap();
    let h_svg = render_trajectory_svg_checked(&h_w).unwrap();
    assert!(h_svg.contains("P: "));
    assert!(h_svg.contains("29/40"));
    assert!(h_svg.contains("E="));
    assert!(h_svg.contains("ANOMALY ORIGIN"));
}

#[test]
fn algorithmic_phase_b_generalizer_maximizes_ratios_and_discovers_cycles() {
    use k_server_anomalies::generalize::{
        PhaseBConfig, discover_best_cycle, extend_hit_with_cycle, extend_horizon_greedy,
        optimize_witness_ratio, run_phase_b_generalizer,
    };
    use k_server_anomalies::report::svg::render_trajectory_svg_checked;

    let cfg = PhaseBConfig {
        seed: 42,
        max_weight: 100,
        sa_iterations: 120,
        max_sa_len: 20,
        max_cycle_states: 800,
        cycle_reps: 3,
        max_extended_len: 36,
    };

    // 1. Seed from a small Phase A FIFO Belady witness -> algorithmically discovers the optimal
    //    ratio-2 repeating cycle (10 faults vs 5 faults per 10 requests) without hardcoding!
    let u5 = MetricSpace::Uniform(UniformMetric::new(5).unwrap());
    let fifo_init = InitialConfigPair::distinct_nested(vec![0, 1, 2], 3);
    let fifo_seed = evaluate_hit(
        AlgorithmKind::Fifo,
        u5,
        fifo_init,
        vec![4, 0, 3, 2, 1, 2, 3, 4, 0, 1],
    )
    .unwrap();
    let fifo_cyc = discover_best_cycle(&fifo_seed, cfg.max_cycle_states)
        .unwrap()
        .expect("BFS + Bellman-Ford must automatically discover FIFO ratio-2 cycle");
    assert_eq!(fifo_cyc.cycle_cost_k1, 2 * fifo_cyc.cycle_cost_k);
    let fifo_ext = extend_hit_with_cycle(&fifo_seed, &fifo_cyc, 3, 40).unwrap();
    assert!(fifo_ext.eval.cmp_ratio(&fifo_seed.eval) == std::cmp::Ordering::Greater);

    // 2. Seed from a small-weight Balance anomaly -> weight amplification automatically increases rho!
    let bal_line = MetricSpace::Line(LineMetric::new(vec![0, 1, 5]).unwrap());
    let bal_init = InitialConfigPair::colocated(1, 2);
    let bal_seed = evaluate_hit(AlgorithmKind::Balance, bal_line, bal_init, vec![0, 1]).unwrap();
    let bal_opt = optimize_witness_ratio(&bal_seed, &cfg, 42).unwrap();
    assert!(bal_opt.eval.cmp_ratio(&bal_seed.eval) == std::cmp::Ordering::Greater);

    // 3. Seed from a small-weight Harmonic anomaly -> greedy horizon extension increases delta!
    let har_line = MetricSpace::Line(LineMetric::new(vec![0, 1, 10]).unwrap());
    let har_init = InitialConfigPair::distinct_nested(vec![1], 2);
    let har_seed = evaluate_hit(AlgorithmKind::Harmonic, har_line, har_init, vec![0]).unwrap();
    let har_ext = extend_horizon_greedy(&har_seed, 10).unwrap();
    assert!(har_ext.sequence.len() > har_seed.sequence.len());
    assert!(har_ext.eval.additive_diff > har_seed.eval.additive_diff);

    // 4. End-to-end pipeline from Phase A Witness structs -> Phase B Witnesses + valid SVGs,
    //    including two metric families for the same algorithm (`harmonic` on `line` and `tree`)
    //    to verify Track 2 runs independently per (algorithm, metric_family) without shadowing.
    let har_tree = MetricSpace::Tree(TreeMetric::new(3, vec![(0, 1, 1), (1, 2, 9)]).unwrap());
    let har_tree_init = InitialConfigPair::distinct_nested(vec![1], 2);
    let har_tree_seed =
        evaluate_hit(AlgorithmKind::Harmonic, har_tree, har_tree_init, vec![0]).unwrap();

    let phase_a = vec![
        finalize_witness("seed_fifo".to_string(), &fifo_seed, 42).unwrap(),
        finalize_witness("seed_bal".to_string(), &bal_seed, 42).unwrap(),
        finalize_witness("seed_har_line".to_string(), &har_seed, 42).unwrap(),
        finalize_witness("seed_har_tree".to_string(), &har_tree_seed, 42).unwrap(),
    ];
    let phase_b = run_phase_b_generalizer(&phase_a, &cfg).unwrap();
    assert!(phase_b.len() >= 7);
    assert!(
        phase_b
            .iter()
            .any(|w| w.id == "phaseb_harmonic_line_k1_horizon_ext"),
        "Track 2 must emit harmonic horizon extension for line"
    );
    assert!(
        phase_b
            .iter()
            .any(|w| w.id == "phaseb_harmonic_tree_k1_horizon_ext"),
        "Track 2 must emit harmonic horizon extension for tree independently of line"
    );
    for w in &phase_b {
        let svg = render_trajectory_svg_checked(w)
            .unwrap_or_else(|e| panic!("SVG replay failed for {}: {e}", w.id));
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("ANOMALY ORIGIN"));
    }
}

#[test]
fn non_anomaly_witness_renders_and_is_flagged_in_svg_and_markdown() {
    use k_server_anomalies::report::markdown::{render_summary_markdown, witness_is_anomaly};
    use k_server_anomalies::report::svg::render_trajectory_svg_verified;
    use k_server_anomalies::search::{Witness, WitnessMetrics};

    // Construct a non-anomalous LRU witness on Uniform(4) (cost_k >= cost_k1).
    let u4 = MetricSpace::Uniform(UniformMetric::new(4).unwrap());
    let init = InitialConfigPair::distinct_nested(vec![0, 1], 2);
    let seq = vec![3, 0, 1, 2, 3];
    let (eval, trace) = evaluate_sequence(AlgorithmKind::Lru, &u4, &init, &seq, true).unwrap();
    assert!(!eval.is_anomaly());

    let non_anom = Witness {
        id: "llm_lru_non_anomaly_test".to_string(),
        algorithm: "lru".to_string(),
        metric: u4.to_spec(),
        k: init.k,
        init_mode: init.mode,
        initial_k: init.initial_k,
        initial_k1: init.initial_k1,
        sequence: seq,
        metrics: WitnessMetrics::from(&eval),
        tie_break_tag: TieBreakTag::Unchecked,
        cycle_detected: false,
        seed: 0,
        trace,
    };

    assert!(!witness_is_anomaly(&non_anom));
    let (svg, is_anom) = render_trajectory_svg_verified(&non_anom).unwrap();
    assert!(!is_anom);
    assert!(svg.starts_with("<svg "));
    assert!(svg.contains("NON-ANOMALY"));
    assert!(!svg.contains("Δ = +-"));

    let md = render_summary_markdown(&[non_anom], &[]);
    assert!(md.contains("0 confirmed, 1 flagged NON-ANOMALY"));
    assert!(md.contains("`non_anomaly`"));
    assert!(md.contains("**[NON-ANOMALY]**"));
    // Discovery Matrix must exclude non-anomalous inputs from confirmed cells.
    assert!(md.contains("| `lru` | None |"));
}

#[test]
fn rationale_parser_and_offline_math_formatter_work_without_cdns() {
    use k_server_anomalies::report::rationale::{
        AnomalyFamiliesIndex, format_markdown_inline_to_html, render_families_markdown_to_html,
        render_latex_to_html,
    };

    // 1. Offline LaTeX math conversion (Greek, fractions, sub/superscripts, operators).
    let math_html = render_latex_to_html(r"\rho = \frac{2D + g}{D + 2g} \to 2, \Delta_t \ge 0");
    assert!(math_html.contains('ρ'));
    assert!(math_html.contains("frac-num"));
    assert!(math_html.contains("frac-den"));
    assert!(math_html.contains('→'));
    assert!(math_html.contains("Δ<sub>t</sub>"));
    assert!(math_html.contains('≥'));

    let ext_math = render_latex_to_html(
        r"\rho(r) \xrightarrow{r \to \infty} \frac{4}{3}, \Delta(T) = \Theta(T), \bigl([0,1]\bigr)^r, C_{j+1 \bmod 3}, b \to g^-",
    );
    assert!(ext_math.contains("class=\"xarrow\""));
    assert!(ext_math.contains("xarrow-top"));
    assert!(ext_math.contains("xarrow-right"));
    assert!(!ext_math.contains("xrightarrow"));
    assert!(ext_math.contains("Θ(T)"));
    assert!(!ext_math.contains("Theta"));
    assert!(ext_math.contains("([0,1])<sup>r</sup>"));
    assert!(!ext_math.contains("bigl"));
    assert!(!ext_math.contains("bigr"));
    assert!(ext_math.contains("<span class=\"math-text\">mod</span>"));
    assert!(!ext_math.contains("bmod"));
    assert!(ext_math.contains("g<sup>−</sup>"));

    let inline_html = format_markdown_inline_to_html(
        "Cost $\\text{cost}_2 = 20$ via [SVG](trajectories/llm_demo.svg)",
        Some(""),
    );
    assert!(inline_html.contains("<span class=\"math-text\">cost</span><sub>2</sub>"));
    assert!(inline_html.contains("href=\"traces/llm_demo.html\""));

    // 2. Structured parsing of ANOMALY_FAMILIES.md syntax.
    let sample_md = r#"# Parameterized Families

| Family | Algo | Metric | $k \to k+1$ | Init | Tag | Growth Class | Asymptotic $\rho$ / $\Delta$ | Sample $|\sigma|$ | Exact Sample $\rho$ | Exact Sample $\Delta$ | Witness JSON | SVG Trace |
| :--- | :--- | :--- | :---: | :--- | :--- | :--- | :--- | :---: | :---: | :---: | :--- | :--- |
| **1A. Belady Cycle** | `fifo` | `uniform` | $3 \to 4$ | `distinct_nested` | `strict` | `unbounded_cycle` | $\rho \to 2$, $\Delta \sim \frac{1}{2}|\sigma|$ | 12 | `10/9` | `1/1` | [JSON](../witnesses_llm/llm_fifo_demo.json) | [SVG](trajectories/llm_fifo_demo.svg) |

### 1. `fifo` × `uniform`

*Unbounded-cycle check:* Always cyclic on $K_5$.

#### Family 1A: Belady Queue Cycle (`distinct_nested`, `strict`, `unbounded_cycle`)
- **Metric space:** Uniform $K_5$.
- **Mathematical rationale:** Queue phase desynchronization forces misses in $S_4$.
- **Exact cost behavior:** $\rho \to 2$.
- **Verified sample:** $\text{cost}_3 = 9$. [Witness JSON](../witnesses_llm/llm_fifo_demo.json) | [SVG Trace](trajectories/llm_fifo_demo.svg).
"#;

    let idx = AnomalyFamiliesIndex::parse(sample_md);
    let fam = idx
        .get("llm_fifo_demo")
        .expect("witness ID must be extracted from family block");
    assert_eq!(fam.short_name, "1A. Belady Cycle");
    assert_eq!(fam.growth_class, "unbounded_cycle");
    assert!(fam.asymptotic_summary.contains("|\\sigma|"));
    assert!(
        fam.rationale
            .as_deref()
            .unwrap_or("")
            .contains("Queue phase desynchronization")
    );
    assert!(
        fam.section_context
            .as_deref()
            .unwrap_or("")
            .contains("Always cyclic")
    );

    let rendered_doc = render_families_markdown_to_html(sample_md, "");
    assert!(rendered_doc.contains("href=\"traces/llm_fifo_demo.html\""));
    assert!(rendered_doc.contains("href=\"witnesses/llm_fifo_demo.json\""));
    assert!(!rendered_doc.contains("\\frac"));
    assert!(!rendered_doc.contains("http://"));
    assert!(!rendered_doc.contains("https://"));
}

#[test]
fn interactive_html_site_generation_and_non_anomaly_flagging() {
    use k_server_anomalies::report::html::{
        SuiteSpec, generate_multi_suite_site, generate_single_suite_site,
    };
    use k_server_anomalies::report::rationale::AnomalyFamiliesIndex;
    use k_server_anomalies::report::svg::render_interactive_svg_bundle;
    use k_server_anomalies::report::trace::replay_visual_trace;
    use k_server_anomalies::search::{Witness, WitnessMetrics};

    // Confirmed Balance anomaly on a weighted 1D line.
    let line = MetricSpace::Line(LineMetric::new(vec![0, 1, 11]).unwrap());
    let bal_init = InitialConfigPair::colocated(1, 2);
    let bal_hit = evaluate_hit(AlgorithmKind::Balance, line, bal_init, vec![0, 1]).unwrap();
    let bal_w = finalize_witness("llm_balance_line_k1_demo".to_string(), &bal_hit, 42).unwrap();

    // Verify reusable per-step SVG bundle and animation metadata attributes.
    let vt = replay_visual_trace(&bal_w).unwrap();
    let bundle = render_interactive_svg_bundle(&bal_w, &vt);
    assert_eq!(bundle.step_svgs_k.len(), bal_w.sequence.len() + 1);
    assert_eq!(bundle.step_svgs_k1.len(), bal_w.sequence.len() + 1);
    assert_eq!(bundle.cost_chart_points.len(), bal_w.sequence.len() + 1);
    assert!(bundle.cost_chart_svg.contains("cost-cursor"));
    assert!(bundle.cost_chart_svg.contains("chart-hit"));
    assert!(bundle.step_svgs_k[0].contains("class=\"anim-srv\""));
    assert!(bundle.step_svgs_k[1].contains("class=\"anim-move-arc\""));
    assert!(bundle.step_svgs_k[1].contains("class=\"anim-req-ring\""));

    // Non-anomalous LRU witness to verify §6.5 HTML flagging.
    let u4 = MetricSpace::Uniform(UniformMetric::new(4).unwrap());
    let lru_init = InitialConfigPair::distinct_nested(vec![0, 1], 2);
    let lru_seq = vec![3, 0, 1, 2];
    let (lru_eval, lru_trace) =
        evaluate_sequence(AlgorithmKind::Lru, &u4, &lru_init, &lru_seq, true).unwrap();
    let lru_w = Witness {
        id: "phase_a_lru_non_anomaly".to_string(),
        algorithm: "lru".to_string(),
        metric: u4.to_spec(),
        k: lru_init.k,
        init_mode: lru_init.mode,
        initial_k: lru_init.initial_k,
        initial_k1: lru_init.initial_k1,
        sequence: lru_seq,
        metrics: WitnessMetrics::from(&lru_eval),
        tie_break_tag: TieBreakTag::Unchecked,
        cycle_detected: false,
        seed: 0,
        trace: lru_trace,
    };

    let fam_md = r#"# Families
#### Family 8A: Debt Overshoot (`colocated`, `strict`, `bounded_length_weight_scaling`)
- **Metric space:** 3-vertex line $[0, 1, 11]$.
- **Mathematical rationale:** Server $s_0$ accumulates debt $c_0 = 11$, triggering $s_1$ across distance $10$.
- **Verified sample:** [Witness JSON](../witnesses_llm/llm_balance_line_k1_demo.json) | [SVG Trace](trajectories/llm_balance_line_k1_demo.svg).
"#;
    let fam_idx = AnomalyFamiliesIndex::parse(fam_md);

    let tmp_dir = std::env::temp_dir().join("kserver_html_site_test");
    if tmp_dir.exists() {
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    let phase_a_list = vec![lru_w];
    let llm_list = vec![bal_w];
    let suites = vec![
        SuiteSpec {
            slug: "phase_a",
            title: "Phase A",
            short_title: "Phase A",
            description: "Phase A test suite",
            witnesses: &phase_a_list,
            families: None,
        },
        SuiteSpec {
            slug: "llm",
            title: "Phase C — LLM Parameterized Input Families",
            short_title: "Phase C",
            description: "LLM test suite",
            witnesses: &llm_list,
            families: Some(&fam_idx),
        },
    ];

    let summary = generate_multi_suite_site(&tmp_dir, &suites).unwrap();
    assert_eq!(summary.suites_written, 2);
    assert_eq!(summary.traces_written, 2);
    assert_eq!(summary.non_anomaly_count, 1);

    // Verify site files and zero external CDN links.
    assert!(tmp_dir.join(".nojekyll").exists());
    assert!(tmp_dir.join("index.html").exists());
    assert!(tmp_dir.join("assets/viewer.css").exists());
    assert!(tmp_dir.join("assets/viewer.js").exists());
    assert!(tmp_dir.join("llm/families.html").exists());
    assert!(
        tmp_dir
            .join("llm/witnesses/llm_balance_line_k1_demo.json")
            .exists()
    );

    let llm_trace_html =
        std::fs::read_to_string(tmp_dir.join("llm/traces/llm_balance_line_k1_demo.html")).unwrap();
    assert!(llm_trace_html.contains("LLM Input Family Rationale"));
    assert!(llm_trace_html.contains("accumulates debt"));
    assert!(llm_trace_html.contains("id=\"trace-data\""));
    assert!(llm_trace_html.contains("\"cell_w\""));
    assert!(llm_trace_html.contains("\"cell_h\""));
    assert!(llm_trace_html.contains("1× (Normal)"));
    assert!(llm_trace_html.contains("0.5× (Slow)"));
    // Zero external CDN requests (only the standard inline SVG namespace URI may appear).
    assert!(!llm_trace_html.contains("https://"));
    assert!(!llm_trace_html.contains("src=\"http"));
    assert!(!llm_trace_html.contains("href=\"http"));

    let viewer_js = std::fs::read_to_string(tmp_dir.join("assets/viewer.js")).unwrap();
    assert!(viewer_js.contains("requestAnimationFrame"));
    assert!(viewer_js.contains("preparePanelTransition"));
    assert!(viewer_js.contains("easeInOutCubic"));
    assert!(viewer_js.contains("BASE_ANIM_MS"));

    let viewer_css = std::fs::read_to_string(tmp_dir.join("assets/viewer.css")).unwrap();
    assert!(viewer_css.contains(".anim-srv.is-moving"));

    let non_anom_html =
        std::fs::read_to_string(tmp_dir.join("phase_a/traces/phase_a_lru_non_anomaly.html"))
            .unwrap();
    assert!(non_anom_html.contains("NON-ANOMALY"));
    assert!(non_anom_html.contains("anim-queue-slot"));

    // Verify single-suite helper (`report --html`).
    let single_dir = tmp_dir.join("single_suite");
    let single_summary = generate_single_suite_site(&single_dir, &suites[1]).unwrap();
    assert_eq!(single_summary.traces_written, 1);
    assert!(single_dir.join("index.html").exists());
    assert!(
        single_dir
            .join("traces/llm_balance_line_k1_demo.html")
            .exists()
    );

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn witness_spec_and_replay_validation_rejects_malformed_inputs() {
    use k_server_anomalies::report::trace::replay_visual_trace;

    // 1. MetricSpace::from_spec rejects inconsistent distances or mismatched n.
    let line = MetricSpace::Line(LineMetric::new(vec![0, 2, 7]).unwrap());
    let mut bad_n = line.to_spec();
    bad_n.n = 4;
    assert!(MetricSpace::from_spec(&bad_n).is_err());

    let mut bad_dists = line.to_spec();
    bad_dists.distances[0][2] = 99;
    bad_dists.distances[2][0] = 99;
    assert!(MetricSpace::from_spec(&bad_dists).is_err());

    // 2. replay_visual_trace rejects invalid init_mode, out-of-bounds vertices, wrong metric
    //    for algorithm, and mismatched derived metrics (ratio / additive_diff).
    let hit = evaluate_hit(
        AlgorithmKind::Balance,
        MetricSpace::Line(LineMetric::new(vec![0, 1, 11]).unwrap()),
        InitialConfigPair::colocated(1, 2),
        vec![0, 1],
    )
    .unwrap();
    let valid_w = finalize_witness("valid_bal".to_string(), &hit, 42).unwrap();
    assert!(replay_visual_trace(&valid_w).is_ok());

    let mut bad_bounds = valid_w.clone();
    bad_bounds.sequence.push(99);
    assert!(replay_visual_trace(&bad_bounds).is_err());

    let mut bad_init = valid_w.clone();
    bad_init.initial_k1 = vec![2, 0]; // violates colocated
    assert!(replay_visual_trace(&bad_init).is_err());

    let mut bad_ratio = valid_w.clone();
    bad_ratio.metrics.ratio = "999/1".to_string();
    assert!(replay_visual_trace(&bad_ratio).is_err());

    let mut bad_algo_metric = valid_w;
    bad_algo_metric.algorithm = "fifo".to_string(); // fifo not valid on line
    assert!(replay_visual_trace(&bad_algo_metric).is_err());
}
