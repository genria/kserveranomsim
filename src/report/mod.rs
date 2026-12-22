//! Post-discovery witness pipeline, JSON export, Markdown reporting, and SVG plotting.

pub mod html;
pub mod json;
pub mod markdown;
pub mod rationale;
pub mod svg;
pub mod trace;

use std::collections::HashMap;

use num_rational::BigRational;
use num_traits::{Signed, Zero};
use rand::SeedableRng;
use rand::rngs::StdRng;

use crate::algo::{
    AlgoStateKey, AlgorithmKind, DeterministicAlgo, ExactEvaluation, HarmonicAlgo,
    InitialConfigPair, KServerAlgo, evaluate_sequence,
};
use crate::metric::{Distance, Metric, MetricSpace, VertexId};
use crate::search::{SearchHit, TieBreakTag, Witness, WitnessMetrics};

/// Minimizes a discovered anomaly by greedily removing redundant requests and unused vertices
/// while preserving `cost_{k+1} > cost_k`.
pub fn minimize_witness(hit: &SearchHit) -> Result<SearchHit, String> {
    let mut seq = hit.sequence.clone();
    let mut eval = hit.eval.clone();

    // 1. Greedy request deletion until fixpoint.
    loop {
        let mut dropped = false;
        let mut idx = 0;
        while idx < seq.len() {
            if seq.len() <= 1 {
                break;
            }
            let mut candidate = Vec::with_capacity(seq.len() - 1);
            candidate.extend_from_slice(&seq[..idx]);
            candidate.extend_from_slice(&seq[idx + 1..]);
            let (cand_eval, _) =
                evaluate_sequence(hit.algorithm, &hit.metric, &hit.init, &candidate, false)?;
            if cand_eval.is_anomaly() {
                seq = candidate;
                eval = cand_eval;
                dropped = true;
            } else {
                idx += 1;
            }
        }
        if !dropped {
            break;
        }
    }

    // 2. Drop unused vertices (vertices appearing in neither initial configs nor `seq`).
    let mut active = Vec::new();
    active.extend_from_slice(&hit.init.initial_k);
    active.extend_from_slice(&hit.init.initial_k1);
    active.extend_from_slice(&seq);
    active.sort_unstable();
    active.dedup();

    let (mut metric, mut init) = (hit.metric.clone(), hit.init.clone());
    if active.len() < metric.num_vertices()
        && let Ok((restricted, remap)) = metric.restrict(&active)
    {
        let new_init_k: Vec<VertexId> = init
            .initial_k
            .iter()
            .map(|&v| remap[v].expect("active vertex must remain mapped"))
            .collect();
        let new_init_k1: Vec<VertexId> = init
            .initial_k1
            .iter()
            .map(|&v| remap[v].expect("active vertex must remain mapped"))
            .collect();
        let new_seq: Vec<VertexId> = seq
            .iter()
            .map(|&v| remap[v].expect("active vertex must remain mapped"))
            .collect();
        let new_init = InitialConfigPair {
            mode: init.mode,
            k: init.k,
            initial_k: new_init_k,
            initial_k1: new_init_k1,
        };
        if let Ok((cand_eval, _)) =
            evaluate_sequence(hit.algorithm, &restricted, &new_init, &new_seq, false)
            && cand_eval.is_anomaly()
        {
            metric = restricted;
            init = new_init;
            seq = new_seq;
            eval = cand_eval;
        }
    }

    Ok(SearchHit {
        algorithm: hit.algorithm,
        metric,
        init,
        sequence: seq,
        eval,
    })
}

/// Tests whether an anomaly survives deterministic integer-scaled perturbations (`*100 +/- 1`,
/// re-closed) to classify it as `TieBreakTag::Strict` vs. `TieBreakTag::TieDependent`.
pub fn tag_tie_breaking(
    hit: &SearchHit,
    seed: u64,
    num_trials: usize,
) -> Result<TieBreakTag, String> {
    let mut rng = StdRng::seed_from_u64(seed ^ 0xA5A5_5A5A_1234_5678);
    let trials = num_trials.max(1);

    for _ in 0..trials {
        let perturbed = hit
            .metric
            .perturb_scaled(100, &mut rng)
            .map_err(|e| format!("perturbation failed: {e}"))?;
        if !hit.algorithm.supports_perturbed_metric(&perturbed) {
            return Ok(TieBreakTag::Unchecked);
        }
        let (eval, _) =
            evaluate_sequence(hit.algorithm, &perturbed, &hit.init, &hit.sequence, false)?;
        if !eval.is_anomaly() {
            return Ok(TieBreakTag::TieDependent);
        }
    }
    Ok(TieBreakTag::Strict)
}

/// Detects whether repeating or executing the witness causes the joint algorithm state
/// `(state_k, state_k1)` to repeat with strictly positive net `delta = cost_{k+1} - cost_k`.
///
/// A detected positive-delta cycle proves the anomaly yields unbounded additive cost $\Delta$
/// upon repeating the cyclic request block (essential input for Phase B).
pub fn detect_cycle(hit: &SearchHit) -> Result<bool, String> {
    if hit.sequence.is_empty() {
        return Ok(false);
    }

    if hit.algorithm == AlgorithmKind::Harmonic {
        return Ok(detect_cycle_harmonic(hit));
    }

    let mut algo_k = DeterministicAlgo::new(
        hit.algorithm,
        &hit.metric,
        &hit.init.initial_k,
        hit.init.mode,
    )?;
    let mut algo_k1 = DeterministicAlgo::new(
        hit.algorithm,
        &hit.metric,
        &hit.init.initial_k1,
        hit.init.mode,
    )?;

    // Track minimum delta previously seen at each canonical joint state.
    let mut seen: HashMap<(AlgoStateKey, AlgoStateKey), Distance> = HashMap::new();
    seen.insert((algo_k.canonical_state(), algo_k1.canonical_state()), 0);

    let mut delta: Distance = 0;
    // Replay up to 4 passes of the witness sequence to detect both in-sequence cycles
    // and cycles closed upon repeating the witness block.
    let max_passes = 4;
    for _pass in 0..max_passes {
        for &req in &hit.sequence {
            let sc_k = algo_k.serve(&hit.metric, req);
            let sc_k1 = algo_k1.serve(&hit.metric, req);
            delta += sc_k1 - sc_k;
            let key = (algo_k.canonical_state(), algo_k1.canonical_state());
            if let Some(&prev_delta) = seen.get(&key) {
                if delta > prev_delta {
                    return Ok(true);
                }
                if delta < prev_delta {
                    seen.insert(key, delta);
                }
            } else {
                seen.insert(key, delta);
            }
        }
    }

    Ok(false)
}

fn detect_cycle_harmonic(hit: &SearchHit) -> bool {
    let mut algo_k = HarmonicAlgo::new(&hit.init.initial_k);
    let mut algo_k1 = HarmonicAlgo::new(&hit.init.initial_k1);

    let mut seen: HashMap<(HarmonicAlgo, HarmonicAlgo), BigRational> = HashMap::new();
    seen.insert((algo_k.clone(), algo_k1.clone()), BigRational::zero());

    let mut delta = BigRational::zero();
    for _pass in 0..2 {
        for &req in &hit.sequence {
            let sc_k = algo_k.serve(&hit.metric, req);
            let sc_k1 = algo_k1.serve(&hit.metric, req);
            delta += sc_k1 - sc_k;
            let key = (algo_k.clone(), algo_k1.clone());
            if let Some(prev_delta) = seen.get(&key) {
                if (&delta - prev_delta).is_positive() {
                    return true;
                }
                if &delta < prev_delta {
                    seen.insert(key, delta.clone());
                }
            } else {
                seen.insert(key, delta.clone());
            }
        }
    }
    false
}

/// Runs the full post-discovery pipeline (minimize -> tie-break tag -> cycle check -> trace)
/// and produces a canonical serializable `Witness`.
pub fn finalize_witness(id: String, hit: &SearchHit, seed: u64) -> Result<Witness, String> {
    let minimized = minimize_witness(hit)?;
    let tie_break_tag = tag_tie_breaking(&minimized, seed, 8)?;
    let cycle_detected = detect_cycle(&minimized)?;
    let (eval, trace) = evaluate_sequence(
        minimized.algorithm,
        &minimized.metric,
        &minimized.init,
        &minimized.sequence,
        true,
    )?;

    Ok(Witness {
        id,
        algorithm: minimized.algorithm.as_str().to_string(),
        metric: minimized.metric.to_spec(),
        k: minimized.init.k,
        init_mode: minimized.init.mode,
        initial_k: minimized.init.initial_k,
        initial_k1: minimized.init.initial_k1,
        sequence: minimized.sequence,
        metrics: WitnessMetrics::from(&eval),
        tie_break_tag,
        cycle_detected,
        seed,
        trace,
    })
}

/// Helper to build a `SearchHit` directly from raw components (primarily for tests & replay).
pub fn evaluate_hit(
    algorithm: AlgorithmKind,
    metric: MetricSpace,
    init: InitialConfigPair,
    sequence: Vec<VertexId>,
) -> Result<SearchHit, String> {
    let (eval, _) = evaluate_sequence(algorithm, &metric, &init, &sequence, false)?;
    Ok(SearchHit {
        algorithm,
        metric,
        init,
        sequence,
        eval,
    })
}

/// Formats an `ExactEvaluation` concisely for terminal summaries.
pub fn format_eval_brief(eval: &ExactEvaluation) -> String {
    let ratio = crate::algo::format_ratio_opt(&eval.ratio);
    let ck = crate::algo::format_big_rational(&eval.cost_k);
    let ck1 = crate::algo::format_big_rational(&eval.cost_k1);
    format!("cost {ck} -> {ck1} (rho={ratio})")
}
