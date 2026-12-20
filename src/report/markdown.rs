//! Markdown exploration summary generator with exact summary tables and ASCII traces.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::str::FromStr;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::Zero;

use crate::algo::{AlgorithmKind, format_big_rational};
use crate::report::json::NearMissRecord;
use crate::search::heuristic::MetricFamily;
use crate::search::{TieBreakTag, Witness};

/// Parses a serialized exact rational string (`"num/den"` or `"inf"`) for sorting/summing.
pub fn parse_rational_str(s: &str) -> Option<BigRational> {
    if s == "inf" {
        return None;
    }
    let (num_s, den_s) = s.split_once('/')?;
    let num = BigInt::from_str(num_s).ok()?;
    let den = BigInt::from_str(den_s).ok()?;
    if den.is_zero() {
        return None;
    }
    Some(BigRational::new(num, den))
}

/// Returns `true` iff the serialized exact metrics of `witness` satisfy `cost_{k+1} > cost_k`.
pub fn witness_is_anomaly(witness: &Witness) -> bool {
    match (
        parse_rational_str(&witness.metrics.cost_k),
        parse_rational_str(&witness.metrics.cost_k1),
    ) {
        (Some(ck), Some(ck1)) => ck1 > ck,
        _ => false,
    }
}

fn cmp_ratio_str(a: &str, b: &str) -> std::cmp::Ordering {
    match (parse_rational_str(a), parse_rational_str(b)) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some(ra), Some(rb)) => ra.cmp(&rb),
    }
}

/// Renders an ASCII step-by-step execution trace table for a witness.
pub fn render_ascii_trace(witness: &Witness) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Step | Req | S_k (cost / cum)               | S_{{k+1}} (cost / cum)           | Delta"
    );
    let _ = writeln!(
        out,
        "-----+-----+--------------------------------+--------------------------------+------"
    );
    let _ = writeln!(
        out,
        "{:>4} | {:>3} | {:<30} | {:<30} | {:>5}",
        0,
        "-",
        format!("{:?} (init)", witness.initial_k),
        format!("{:?} (init)", witness.initial_k1),
        "0/1"
    );

    let mut cum_k = BigRational::zero();
    let mut cum_k1 = BigRational::zero();

    for step in &witness.trace {
        let sc_k = parse_rational_str(&step.step_cost_k).unwrap_or_else(BigRational::zero);
        let sc_k1 = parse_rational_str(&step.step_cost_k1).unwrap_or_else(BigRational::zero);
        cum_k += &sc_k;
        cum_k1 += &sc_k1;
        let delta = &cum_k1 - &cum_k;

        let col_k = format!(
            "{:?} (+{} / {})",
            step.servers_k,
            step.step_cost_k,
            format_big_rational(&cum_k)
        );
        let col_k1 = format!(
            "{:?} (+{} / {})",
            step.servers_k1,
            step.step_cost_k1,
            format_big_rational(&cum_k1)
        );
        let _ = writeln!(
            out,
            "{:>4} | {:>3} | {:<30} | {:<30} | {}",
            step.step,
            step.request,
            col_k,
            col_k1,
            format_big_rational(&delta)
        );
    }

    out
}

/// Generates the full Markdown summary report (`reports/summary.md`).
pub fn render_summary_markdown(witnesses: &[Witness], near_misses: &[NearMissRecord]) -> String {
    let mut md = String::new();

    let _ = writeln!(
        md,
        "# Belady-Like Anomalies in the $k$-Server Problem — Exploration Summary\n"
    );
    let _ = writeln!(
        md,
        "All costs, ratios, and traces below are computed in exact integer / rational arithmetic (`i64`, `Ratio<i64>`, `BigRational`).\n"
    );

    // 1. Overview Matrix across all (algorithm, metric_family) pairs.
    let _ = writeln!(md, "## 1. Discovery Matrix (Algorithm × Metric Family)\n");
    let _ = writeln!(md, "| Algorithm | Uniform | 1D Line | Tree | General |");
    let _ = writeln!(md, "| :--- | :--- | :--- | :--- | :--- |");

    let mut best_by_cell: BTreeMap<(&str, &str), &Witness> = BTreeMap::new();
    for w in witnesses {
        if !witness_is_anomaly(w) {
            continue;
        }
        let key = (w.algorithm.as_str(), w.metric.kind.as_str());
        let replace = match best_by_cell.get(&key) {
            None => true,
            Some(prev) => {
                cmp_ratio_str(&w.metrics.ratio, &prev.metrics.ratio) == std::cmp::Ordering::Greater
            }
        };
        if replace {
            best_by_cell.insert(key, w);
        }
    }

    let mut best_nm_by_cell: BTreeMap<(&str, &str), &NearMissRecord> = BTreeMap::new();
    for nm in near_misses {
        let key = (nm.algorithm.as_str(), nm.metric_family.as_str());
        let replace = match best_nm_by_cell.get(&key) {
            None => true,
            Some(prev) => cmp_ratio_str(&nm.ratio, &prev.ratio) == std::cmp::Ordering::Greater,
        };
        if replace {
            best_nm_by_cell.insert(key, nm);
        }
    }

    for &algo in AlgorithmKind::all() {
        let a = algo.as_str();
        let mut cells = Vec::new();
        for &fam in MetricFamily::all() {
            let f = fam.as_str();
            let applicable = match algo {
                AlgorithmKind::Fifo | AlgorithmKind::Lru => fam == MetricFamily::Uniform,
                AlgorithmKind::LazyDc => {
                    matches!(fam, MetricFamily::Line | MetricFamily::Tree)
                }
                _ => true,
            };
            if !applicable {
                cells.push("— (N/A)".to_string());
            } else if let Some(w) = best_by_cell.get(&(a, f)) {
                let tag_short = match w.tie_break_tag {
                    TieBreakTag::Strict => "strict",
                    TieBreakTag::TieDependent => "tie-dep",
                    TieBreakTag::Unchecked => "unchecked",
                };
                let cyc = if w.cycle_detected { ", cycle" } else { "" };
                cells.push(format!("**ρ = {}** ({tag_short}{cyc})", w.metrics.ratio));
            } else if let Some(nm) = best_nm_by_cell.get(&(a, f)) {
                cells.push(format!("None (near-miss ρ = {})", nm.ratio));
            } else {
                cells.push("None".to_string());
            }
        }
        let _ = writeln!(
            md,
            "| `{a}` | {} | {} | {} | {} |",
            cells[0], cells[1], cells[2], cells[3]
        );
    }

    // 2. Witness Table
    let confirmed_count = witnesses.iter().filter(|w| witness_is_anomaly(w)).count();
    let non_anomaly_count = witnesses.len() - confirmed_count;
    if non_anomaly_count == 0 {
        let _ = writeln!(
            md,
            "\n## 2. Discovered Anomaly Witnesses ({})\n",
            witnesses.len()
        );
    } else {
        let _ = writeln!(
            md,
            "\n## 2. Discovered Anomaly Witnesses ({confirmed_count} confirmed, {non_anomaly_count} flagged NON-ANOMALY)\n"
        );
    }
    if witnesses.is_empty() {
        let _ = writeln!(md, "_No anomaly witnesses recorded yet._\n");
    } else {
        let _ = writeln!(
            md,
            "| Witness ID | Algo | Metric | $k \\to k+1$ | Init | $|\\sigma|$ | Cost ($k \\to k+1$) | $\\rho$ | $\\Delta$ | $\\Delta/|\\sigma|$ | $\\Delta/\\text{{diam}}$ | Tag | Cycle | Seed | Trajectory |"
        );
        let _ = writeln!(
            md,
            "| :--- | :--- | :--- | :---: | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :--- | :---: | :---: | :--- |"
        );
        for w in witnesses {
            let is_anom = witness_is_anomaly(w);
            let tag = match w.tie_break_tag {
                TieBreakTag::Strict => "strict",
                TieBreakTag::TieDependent => "tie_dependent",
                TieBreakTag::Unchecked => "unchecked",
            };
            let tag_display = if is_anom {
                format!("`{tag}`")
            } else {
                format!("`{tag}` (`non_anomaly`)")
            };
            let cyc = if w.cycle_detected { "yes" } else { "no" };
            let _ = writeln!(
                md,
                "| `{}` | `{}` | {} ($n={}$) | {}→{} | `{}` | {} | {} → {} | **{}** | {} | {} | {} | {} | {} | {} | [SVG](trajectories/{}.svg) |",
                w.id,
                w.algorithm,
                w.metric.kind,
                w.metric.n,
                w.k,
                w.k + 1,
                w.init_mode,
                w.sequence.len(),
                w.metrics.cost_k,
                w.metrics.cost_k1,
                w.metrics.ratio,
                w.metrics.additive_diff,
                w.metrics.per_request_diff,
                w.metrics.normalized_diff,
                tag_display,
                cyc,
                w.seed,
                w.id
            );
        }
    }

    // 3. Detailed Step-by-Step ASCII Traces
    if !witnesses.is_empty() {
        let _ = writeln!(md, "\n## 3. Detailed Witness Traces\n");
        for w in witnesses {
            let is_anom = witness_is_anomaly(w);
            let status_suffix = if is_anom { "" } else { " **[NON-ANOMALY]**" };
            let _ = writeln!(
                md,
                "### `{}` (`{}` on {}, $k = {} \\to {}$, `{}`){}\n",
                w.id,
                w.algorithm,
                w.metric.kind,
                w.k,
                w.k + 1,
                w.init_mode,
                status_suffix
            );
            if !is_anom {
                let _ = writeln!(
                    md,
                    "- **Status:** `NON-ANOMALY` (`cost_k1 <= cost_k`; not a confirmed Belady-like anomaly)"
                );
            }
            let _ = writeln!(
                md,
                "- **Sequence ($|\\sigma| = {}$):** `{:?}`",
                w.sequence.len(),
                w.sequence
            );
            let _ = writeln!(
                md,
                "- **Initial configs:** `S_k = {:?}`, `S_{{k+1}} = {:?}`",
                w.initial_k, w.initial_k1
            );
            if let Some(coords) = &w.metric.coordinates {
                let _ = writeln!(md, "- **Line coordinates:** `{coords:?}`");
            }
            if let Some(edges) = &w.metric.edges {
                let _ = writeln!(md, "- **Tree edges `(u, v, w)`:** `{edges:?}`");
            }
            let _ = writeln!(
                md,
                "- **Exact metrics:** `cost_k = {}`, `cost_k1 = {}`, `ratio = {}`, `delta = {}`, `per_req = {}`, `norm_diam = {}`",
                w.metrics.cost_k,
                w.metrics.cost_k1,
                w.metrics.ratio,
                w.metrics.additive_diff,
                w.metrics.per_request_diff,
                w.metrics.normalized_diff
            );
            let _ = writeln!(
                md,
                "- **Trajectory plot:** [trajectories/{}.svg](trajectories/{}.svg)\n",
                w.id, w.id
            );
            let _ = writeln!(md, "```text");
            md.push_str(&render_ascii_trace(w));
            let _ = writeln!(md, "```\n");
        }
    }

    // 4. Tier 3 Near-Miss Inspection
    let _ = writeln!(md, "## 4. Tier 3: Near-Miss Inspection ($\\rho \\le 1$)\n");
    if near_misses.is_empty() {
        let _ = writeln!(
            md,
            "_No near-miss entries recorded (either anomalies were found for all tested pairs or Tier 3 records were not generated)._\n"
        );
    } else {
        // Group by (algorithm, metric_family) and display only pairs that had no anomaly found.
        let mut grouped: BTreeMap<(&str, &str), Vec<&NearMissRecord>> = BTreeMap::new();
        for nm in near_misses {
            let key = (nm.algorithm.as_str(), nm.metric_family.as_str());
            if best_by_cell.contains_key(&key) {
                continue;
            }
            grouped.entry(key).or_default().push(nm);
        }

        if grouped.is_empty() {
            let _ = writeln!(
                md,
                "_All searched `(algorithm, metric_family)` pairs with near-misses also discovered at least one strict anomaly._\n"
            );
        } else {
            for ((algo, fam), mut list) in grouped {
                list.sort_by(|a, b| {
                    cmp_ratio_str(&b.ratio, &a.ratio)
                        .then_with(|| a.sequence.len().cmp(&b.sequence.len()))
                });
                list.truncate(10);
                let _ = writeln!(
                    md,
                    "### `{algo}` on `{fam}` (Top {} Near-Misses)\n",
                    list.len()
                );
                let _ = writeln!(
                    md,
                    "| # | Metric | $k \\to k+1$ | Init | Cost ($k \\to k+1$) | $\\rho$ | Sequence | Seed |"
                );
                let _ = writeln!(
                    md,
                    "| :---: | :--- | :---: | :--- | :---: | :---: | :--- | :---: |"
                );
                for (i, nm) in list.iter().enumerate() {
                    let _ = writeln!(
                        md,
                        "| {} | `{}` | {}→{} | `{}` | {} → {} | {} | `{:?}` | {} |",
                        i + 1,
                        nm.metric_label,
                        nm.k,
                        nm.k + 1,
                        nm.init_mode,
                        nm.cost_k,
                        nm.cost_k1,
                        nm.ratio,
                        nm.sequence,
                        nm.seed
                    );
                }
                md.push('\n');
            }
        }
    }

    md
}
