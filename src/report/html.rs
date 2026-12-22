//! Self-contained interactive HTML trace explorer and multi-suite static site generator
//! for local browsing and GitHub Pages publishing (PLAN.md §6.6).
//!
//! All coordinates, costs, rankings, and metric snapshots are computed in exact integer /
//! rational arithmetic in Rust—zero floating-point arithmetic, zero external CDNs.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::fs;
use std::path::Path;

use num_traits::Signed;
use serde::Serialize;

use crate::algo::AlgorithmKind;
use crate::metric::{Metric, MetricSpace};
use crate::report::markdown::{parse_rational_str, witness_is_anomaly};
use crate::report::rationale::{
    AnomalyFamiliesIndex, FamilyRationale, format_markdown_block_inline,
    format_markdown_inline_to_html, render_families_markdown_to_html,
};
use crate::report::svg::{
    SERVER_COLORS, compact_ratio, compact_rational, escape_xml, format_tree_point,
    render_interactive_svg_bundle, signed_rational,
};
use crate::report::trace::{
    AlgoStepAnnotation, DetSnapshot, HarmonicSnapshot, PagingAction, SnapshotState, StepRow,
    VisualTrace, replay_visual_trace,
};
use crate::search::heuristic::MetricFamily;
use crate::search::{TieBreakTag, Witness};

/// Input specification for one report suite included in the static HTML site.
pub struct SuiteSpec<'a> {
    /// Directory slug inside the output site (e.g., `"phase_a"`, `"phase_b"`, `"llm"`).
    pub slug: &'a str,
    /// Full display title of the suite.
    pub title: &'a str,
    /// Compact navigation label for the suite switcher bar.
    pub short_title: &'a str,
    /// Human-readable description shown on the landing page and suite header.
    pub description: &'a str,
    /// Canonical JSON witnesses belonging to this suite.
    pub witnesses: &'a [Witness],
    /// Optional parsed `ANOMALY_FAMILIES.md` index (for LLM-synthesized suites).
    pub families: Option<&'a AnomalyFamiliesIndex>,
}

/// Summary statistics returned after generating a static HTML site.
#[derive(Debug, Clone, Default)]
pub struct SiteBuildSummary {
    pub suites_written: usize,
    pub traces_written: usize,
    pub non_anomaly_count: usize,
}

#[derive(Debug, Clone)]
struct SuiteStats {
    total_witnesses: usize,
    confirmed_anomalies: usize,
    non_anomalies: usize,
    covered_pairs: usize,
    cycle_count: usize,
    best_ratio: String,
    has_families_page: bool,
}

struct ReplayedWitness<'a> {
    witness: &'a Witness,
    trace: VisualTrace,
}

#[derive(Serialize)]
struct TracePayload {
    id: String,
    k: usize,
    total_steps: usize,
    first_diverge: Option<usize>,
    anomaly_origin: Option<usize>,
    cycle_start: Option<usize>,
    cycle_end: Option<usize>,
    block_repeat_cycle: bool,
    is_anomaly: bool,
    steps: Vec<StepPayload>,
}

#[derive(Serialize)]
struct BadgePayload {
    kind: &'static str,
    label: String,
}

#[derive(Serialize)]
struct StepPayload {
    step: usize,
    request: Option<usize>,
    request_label: String,
    svg_k: String,
    svg_k1: String,
    step_cost_k: String,
    step_cost_k1: String,
    cum_cost_k: String,
    cum_cost_k1: String,
    step_delta: String,
    cum_delta: String,
    step_delta_sign: i8,
    cum_delta_sign: i8,
    border_state: &'static str,
    badges: Vec<BadgePayload>,
    detail_k: String,
    detail_k1: String,
    summary_note: String,
    chart_x: i64,
    chart_yk: i64,
    chart_yk1: i64,
}

/// Generates a unified multi-suite static HTML site in `output_dir` (default: `docs/`)
/// with `.nojekyll`, shared `assets/`, a landing page `index.html`, per-suite browsers,
/// interactive trace viewers, raw witness JSON downloads, and LLM family synthesis pages.
pub fn generate_multi_suite_site(
    output_dir: &Path,
    suites: &[SuiteSpec<'_>],
) -> Result<SiteBuildSummary, String> {
    fs::create_dir_all(output_dir)
        .map_err(|e| format!("failed to create '{}': {e}", output_dir.display()))?;

    // Clear stale generated subtrees so the site always mirrors the latest local run cleanly.
    clear_stale_site_paths(output_dir, suites)?;

    // Write `.nojekyll` and shared offline assets.
    write_file_str(&output_dir.join(".nojekyll"), "")?;
    let assets_dir = output_dir.join("assets");
    fs::create_dir_all(&assets_dir)
        .map_err(|e| format!("failed to create '{}': {e}", assets_dir.display()))?;
    write_file_str(&assets_dir.join("viewer.css"), VIEWER_CSS)?;
    write_file_str(&assets_dir.join("viewer.js"), VIEWER_JS)?;

    let nav_items: Vec<(String, String)> = suites
        .iter()
        .map(|s| (s.slug.to_string(), s.short_title.to_string()))
        .collect();

    let mut summary = SiteBuildSummary::default();
    let mut suite_stats_list: Vec<(&SuiteSpec<'_>, SuiteStats)> = Vec::with_capacity(suites.len());

    for suite in suites {
        let suite_dir = output_dir.join(suite.slug);
        let stats = generate_suite_pages(&suite_dir, suite, &nav_items, true)?;
        summary.suites_written += 1;
        summary.traces_written += stats.total_witnesses;
        summary.non_anomaly_count += stats.non_anomalies;
        suite_stats_list.push((suite, stats));
    }

    let landing_html = render_landing_page(&suite_stats_list, &nav_items);
    write_file_str(&output_dir.join("index.html"), &landing_html)?;

    Ok(summary)
}

/// Generates a standalone single-suite interactive HTML explorer directly inside `output_dir`
/// (used by `report --html` to emit `<report-dir>/html/`).
pub fn generate_single_suite_site(
    output_dir: &Path,
    suite: &SuiteSpec<'_>,
) -> Result<SiteBuildSummary, String> {
    fs::create_dir_all(output_dir)
        .map_err(|e| format!("failed to create '{}': {e}", output_dir.display()))?;
    for sub in ["assets", "traces", "witnesses"] {
        let p = output_dir.join(sub);
        if p.exists() {
            let _ = fs::remove_dir_all(&p);
        }
    }

    let assets_dir = output_dir.join("assets");
    fs::create_dir_all(&assets_dir)
        .map_err(|e| format!("failed to create '{}': {e}", assets_dir.display()))?;
    write_file_str(&assets_dir.join("viewer.css"), VIEWER_CSS)?;
    write_file_str(&assets_dir.join("viewer.js"), VIEWER_JS)?;

    let nav_items = vec![(suite.slug.to_string(), suite.short_title.to_string())];
    let stats = generate_suite_pages(output_dir, suite, &nav_items, false)?;

    Ok(SiteBuildSummary {
        suites_written: 1,
        traces_written: stats.total_witnesses,
        non_anomaly_count: stats.non_anomalies,
    })
}

fn clear_stale_site_paths(output_dir: &Path, suites: &[SuiteSpec<'_>]) -> Result<(), String> {
    let mut dirs_to_clean: BTreeSet<String> = ["assets", "phase_a", "phase_b", "llm"]
        .into_iter()
        .map(String::from)
        .collect();
    for s in suites {
        dirs_to_clean.insert(s.slug.to_string());
    }
    for name in dirs_to_clean {
        let p = output_dir.join(name);
        if p.exists() {
            fs::remove_dir_all(&p)
                .map_err(|e| format!("failed to clean stale '{}': {e}", p.display()))?;
        }
    }
    Ok(())
}

fn generate_suite_pages(
    suite_dir: &Path,
    suite: &SuiteSpec<'_>,
    nav_items: &[(String, String)],
    is_multi_suite: bool,
) -> Result<SuiteStats, String> {
    let traces_dir = suite_dir.join("traces");
    let witnesses_dir = suite_dir.join("witnesses");
    fs::create_dir_all(&traces_dir)
        .map_err(|e| format!("failed to create '{}': {e}", traces_dir.display()))?;
    fs::create_dir_all(&witnesses_dir)
        .map_err(|e| format!("failed to create '{}': {e}", witnesses_dir.display()))?;

    let mut replayed: Vec<ReplayedWitness<'_>> = Vec::with_capacity(suite.witnesses.len());
    for w in suite.witnesses {
        let trace = replay_visual_trace(w)?;
        replayed.push(ReplayedWitness { witness: w, trace });
    }

    // Deterministic ordering: by algorithm, metric kind, k, then witness ID.
    replayed.sort_by(|a, b| {
        a.witness
            .algorithm
            .cmp(&b.witness.algorithm)
            .then_with(|| a.witness.metric.kind.cmp(&b.witness.metric.kind))
            .then_with(|| a.witness.k.cmp(&b.witness.k))
            .then_with(|| a.witness.id.cmp(&b.witness.id))
    });

    let stats = compute_suite_stats(&replayed, suite.families.is_some());
    let suite_asset_prefix = if is_multi_suite { "../" } else { "" };
    let trace_asset_prefix = if is_multi_suite { "../../" } else { "../" };

    // Write suite index page.
    let suite_html = render_suite_index_page(
        suite,
        &replayed,
        &stats,
        nav_items,
        is_multi_suite,
        suite_asset_prefix,
    );
    write_file_str(&suite_dir.join("index.html"), &suite_html)?;

    // Write optional LLM families synthesis HTML page.
    if let Some(families) = suite.families {
        let fam_html = render_families_page(
            suite,
            families,
            nav_items,
            is_multi_suite,
            suite_asset_prefix,
        );
        write_file_str(&suite_dir.join("families.html"), &fam_html)?;
    }

    // Write each interactive trace page + downloadable raw witness JSON.
    for (idx, rw) in replayed.iter().enumerate() {
        let prev_id = if idx > 0 {
            Some(replayed[idx - 1].witness.id.as_str())
        } else {
            None
        };
        let next_id = if idx + 1 < replayed.len() {
            Some(replayed[idx + 1].witness.id.as_str())
        } else {
            None
        };
        let rationale = suite.families.and_then(|f| f.get(&rw.witness.id));
        let trace_html = render_trace_page(
            suite,
            rw,
            rationale,
            prev_id,
            next_id,
            nav_items,
            is_multi_suite,
            trace_asset_prefix,
        )?;
        write_file_str(
            &traces_dir.join(format!("{}.html", rw.witness.id)),
            &trace_html,
        )?;

        let json_str = serde_json::to_string_pretty(rw.witness)
            .map_err(|e| format!("failed to serialize '{}': {e}", rw.witness.id))?;
        write_file_str(
            &witnesses_dir.join(format!("{}.json", rw.witness.id)),
            &json_str,
        )?;
    }

    Ok(stats)
}

fn compute_suite_stats(replayed: &[ReplayedWitness<'_>], has_families_page: bool) -> SuiteStats {
    let mut confirmed = 0usize;
    let mut non_anomalies = 0usize;
    let mut pairs: BTreeSet<(String, String)> = BTreeSet::new();
    let mut cycle_count = 0usize;
    let mut best_ratio: Option<&str> = None;

    for rw in replayed {
        if rw.trace.is_anomaly {
            confirmed += 1;
            pairs.insert((rw.witness.algorithm.clone(), rw.witness.metric.kind.clone()));
            if rw.witness.cycle_detected {
                cycle_count += 1;
            }
            best_ratio = match best_ratio {
                None => Some(rw.witness.metrics.ratio.as_str()),
                Some(prev) => {
                    if cmp_exact_rational_str(&rw.witness.metrics.ratio, prev)
                        == std::cmp::Ordering::Greater
                    {
                        Some(rw.witness.metrics.ratio.as_str())
                    } else {
                        Some(prev)
                    }
                }
            };
        } else {
            non_anomalies += 1;
        }
    }

    SuiteStats {
        total_witnesses: replayed.len(),
        confirmed_anomalies: confirmed,
        non_anomalies,
        covered_pairs: pairs.len(),
        cycle_count,
        best_ratio: best_ratio.unwrap_or("—").to_string(),
        has_families_page,
    }
}

fn cmp_exact_rational_str(a: &str, b: &str) -> std::cmp::Ordering {
    match (parse_rational_str(a), parse_rational_str(b)) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some(ra), Some(rb)) => ra.cmp(&rb),
    }
}

/// Computes exact ascending integer ranks for a slice of exact rational strings so JavaScript
/// table sorting remains 100% exact without any floating-point conversion in Rust.
fn exact_rational_ranks(values: &[&str]) -> Vec<usize> {
    let mut indexed: Vec<(usize, &str)> = values.iter().copied().enumerate().collect();
    indexed.sort_by(|(_, a), (_, b)| cmp_exact_rational_str(a, b));
    let mut ranks = vec![0usize; values.len()];
    for (rank, (orig_idx, _)) in indexed.into_iter().enumerate() {
        ranks[orig_idx] = rank;
    }
    ranks
}

fn render_topbar(
    active_slug: Option<&str>,
    nav_items: &[(String, String)],
    is_multi_suite: bool,
    root_prefix: &str,
) -> String {
    let mut nav = String::new();
    let _ = writeln!(nav, "<header class=\"topbar\"><div class=\"topbar-inner\">");
    let home_href = format!("{root_prefix}index.html");
    let _ = writeln!(
        nav,
        "  <a class=\"brand\" href=\"{home_href}\"><span class=\"brand-mark\">k+1</span> k-Server Anomalies</a>"
    );
    let _ = writeln!(
        nav,
        "  <nav class=\"topbar-nav\" aria-label=\"Report suites\">"
    );
    if is_multi_suite {
        let home_cls = if active_slug.is_none() {
            "nav-link active"
        } else {
            "nav-link"
        };
        let _ = writeln!(
            nav,
            "    <a class=\"{home_cls}\" href=\"{root_prefix}index.html\">Overview</a>"
        );
        for (slug, label) in nav_items {
            let cls = if active_slug == Some(slug.as_str()) {
                "nav-link active"
            } else {
                "nav-link"
            };
            let _ = writeln!(
                nav,
                "    <a class=\"{cls}\" href=\"{root_prefix}{slug}/index.html\">{}</a>",
                escape_xml(label)
            );
        }
    } else if let Some((_slug, label)) = nav_items.first() {
        let _ = writeln!(
            nav,
            "    <a class=\"nav-link active\" href=\"{root_prefix}index.html\">{}</a>",
            escape_xml(label)
        );
    }
    let _ = writeln!(nav, "  </nav>");
    let _ = writeln!(nav, "</div></header>");
    nav
}

fn render_landing_page(
    suite_stats: &[(&SuiteSpec<'_>, SuiteStats)],
    nav_items: &[(String, String)],
) -> String {
    let total_traces: usize = suite_stats.iter().map(|(_, s)| s.total_witnesses).sum();
    let total_confirmed: usize = suite_stats.iter().map(|(_, s)| s.confirmed_anomalies).sum();
    let total_cycles: usize = suite_stats.iter().map(|(_, s)| s.cycle_count).sum();

    let mut body = String::with_capacity(8192);
    body.push_str(&render_topbar(None, nav_items, true, ""));
    let _ = writeln!(body, "<main class=\"container\">");
    let _ = writeln!(
        body,
        r##"<section class="hero">
  <div class="hero-eyebrow">Exact-Arithmetic k-Server Simulator</div>
  <h1>Interactive Belady-Like Anomaly Trace Explorer</h1>
  <p class="hero-sub">Explore verified situations where giving an online <em>k</em>-server algorithm <strong>k + 1</strong> servers strictly <em>increases</em> total movement cost compared to <strong>k</strong> servers on the exact same request sequence. Step forward and backward through metric-embedded snapshots, inspect algorithm internal states, and read mathematical rationales for parameterized LLM input families.</p>
  <div class="kpi-row">
    <div class="kpi"><div class="kpi-val">{}</div><div class="kpi-lbl">Report Suites</div></div>
    <div class="kpi"><div class="kpi-val">{total_traces}</div><div class="kpi-lbl">Interactive Traces</div></div>
    <div class="kpi"><div class="kpi-val">{total_confirmed}</div><div class="kpi-lbl">Confirmed Anomalies</div></div>
    <div class="kpi"><div class="kpi-val">{total_cycles}</div><div class="kpi-lbl">Unbounded Cycles</div></div>
  </div>
</section>"##,
        suite_stats.len()
    );

    let _ = writeln!(body, "<section class=\"section\">");
    let _ = writeln!(body, "  <h2 class=\"section-title\">Report Suites</h2>");
    let _ = writeln!(body, "  <div class=\"suite-grid\">");
    for (suite, st) in suite_stats {
        let non_anom_note = if st.non_anomalies > 0 {
            format!(
                " <span class=\"badge badge-danger\">{} NON-ANOMALY</span>",
                st.non_anomalies
            )
        } else {
            String::new()
        };
        let fam_btn = if st.has_families_page {
            format!(
                "      <a class=\"btn btn-secondary\" href=\"{}/families.html\">Families Synthesis</a>",
                suite.slug
            )
        } else {
            String::new()
        };
        let _ = writeln!(
            body,
            r##"    <article class="suite-card">
      <div class="suite-card-top">
        <span class="suite-tag">{}</span>{non_anom_note}
      </div>
      <h3>{}</h3>
      <p class="suite-desc">{}</p>
      <dl class="suite-stats">
        <div><dt>Confirmed</dt><dd>{} / {}</dd></div>
        <div><dt>(Algo, Metric) Pairs</dt><dd>{}</dd></div>
        <div><dt>Best Exact ρ</dt><dd><code>{}</code></dd></div>
        <div><dt>Positive-Δ Cycles</dt><dd>{}</dd></div>
      </dl>
      <div class="suite-actions">
        <a class="btn btn-primary" href="{}/index.html">Explore Suite →</a>
{fam_btn}
      </div>
    </article>"##,
            escape_xml(suite.short_title),
            escape_xml(suite.title),
            escape_xml(suite.description),
            st.confirmed_anomalies,
            st.total_witnesses,
            st.covered_pairs,
            escape_xml(&st.best_ratio),
            st.cycle_count,
            suite.slug
        );
    }
    let _ = writeln!(body, "  </div>");
    let _ = writeln!(body, "</section>");

    let _ = writeln!(
        body,
        r##"<section class="section">
  <h2 class="section-title">How to Read the Interactive Traces</h2>
  <div class="guide-grid">
    <div class="guide-card">
      <h4>1. Side-by-Side Exact Metric Geometry</h4>
      <p>Every step renders <strong>k servers</strong> (left) alongside <strong>k + 1 servers</strong> (right) on the exact same metric layout—proportional 1D coordinates, weighted trees, circular general graphs, or uniform <em>K<sub>n</sub></em>—using pure integer/rational arithmetic.</p>
    </div>
    <div class="guide-card">
      <h4>2. Algorithm Internal State</h4>
      <p>Inspect <em>why</em> each move happened: FIFO/LRU cache queues, Greedy distance ties, Lazy Double Coverage exact rational virtual diamonds (<code>v<sub>i</sub></code>), Balance(α) scores <code>c<sub>i</sub> + α·d</code>, WFA candidate scores, and Harmonic exact probability distributions.</p>
    </div>
    <div class="guide-card">
      <h4>3. Milestone Jumps &amp; Scrubbing</h4>
      <p>Use <code>←</code> / <code>→</code> keys, the step slider, the clickable request timeline, or the cumulative cost curve to jump directly to <span class="badge badge-warn">DIVERGE</span>, <span class="badge badge-origin">ANOMALY ORIGIN</span> (first step where Δ(t) &gt; 0), or <span class="badge badge-cycle">CYCLE</span> bounds.</p>
    </div>
  </div>
</section>"##
    );

    let _ = writeln!(body, "</main>");
    wrap_html_document(
        "k-Server Belady-Like Anomalies — Interactive Trace Explorer",
        "",
        &body,
    )
}

fn render_suite_index_page(
    suite: &SuiteSpec<'_>,
    replayed: &[ReplayedWitness<'_>],
    stats: &SuiteStats,
    nav_items: &[(String, String)],
    is_multi_suite: bool,
    asset_prefix: &str,
) -> String {
    let mut body = String::with_capacity(16384);
    body.push_str(&render_topbar(
        Some(suite.slug),
        nav_items,
        is_multi_suite,
        asset_prefix,
    ));
    let _ = writeln!(body, "<main class=\"container\">");

    // Breadcrumb & header
    if is_multi_suite {
        let _ = writeln!(
            body,
            "<div class=\"breadcrumbs\"><a href=\"{asset_prefix}index.html\">Overview</a> <span>/</span> <span>{}</span></div>",
            escape_xml(suite.short_title)
        );
    }
    let fam_cta = if stats.has_families_page {
        "<a class=\"btn btn-secondary\" href=\"families.html\">Read Full Families Synthesis →</a>"
    } else {
        ""
    };
    let _ = writeln!(
        body,
        r##"<section class="suite-header">
  <div class="suite-header-row">
    <div>
      <h1>{}</h1>
      <p class="muted">{}</p>
    </div>
    <div class="header-actions">{fam_cta}</div>
  </div>
  <div class="kpi-row">
    <div class="kpi"><div class="kpi-val">{}</div><div class="kpi-lbl">Confirmed Anomalies</div></div>
    <div class="kpi"><div class="kpi-val">{}</div><div class="kpi-lbl">(Algo, Metric) Pairs</div></div>
    <div class="kpi"><div class="kpi-val"><code>{}</code></div><div class="kpi-lbl">Best Exact ρ</div></div>
    <div class="kpi"><div class="kpi-val">{}</div><div class="kpi-lbl">Positive-Δ Cycles</div></div>
  </div>
</section>"##,
        escape_xml(suite.title),
        escape_xml(suite.description),
        stats.confirmed_anomalies,
        stats.covered_pairs,
        escape_xml(&stats.best_ratio),
        stats.cycle_count
    );

    // Interactive Discovery Matrix
    body.push_str(&render_discovery_matrix(replayed));

    // Filter & sort controls
    let has_growth = suite.families.is_some();
    let growth_filter = if has_growth {
        r##"<label class="filter-field">Growth
      <select id="filter-growth">
        <option value="">All classes</option>
        <option value="unbounded_cycle">unbounded_cycle</option>
        <option value="unbounded_horizon">unbounded_horizon</option>
        <option value="bounded_length_weight_scaling">bounded_length_weight_scaling</option>
      </select>
    </label>"##
    } else {
        ""
    };

    let _ = writeln!(
        body,
        r##"<section class="section">
  <div class="section-head">
    <h2 class="section-title">Traces ({})</h2>
    <span id="filter-count" class="muted">Showing {} of {} traces</span>
  </div>
  <div class="filter-bar">
    <label class="filter-field filter-search">Search
      <input id="filter-search" type="search" placeholder="Filter by witness ID, family, algo, metric..."/>
    </label>
    <label class="filter-field">Algorithm
      <select id="filter-algo">
        <option value="">All algorithms</option>
        <option value="fifo">fifo</option>
        <option value="lru">lru</option>
        <option value="greedy">greedy</option>
        <option value="lazy-dc">lazy-dc</option>
        <option value="balance">balance (α=1)</option>
        <option value="balance2">balance2 (α=2)</option>
        <option value="wfa">wfa</option>
        <option value="harmonic">harmonic</option>
      </select>
    </label>
    <label class="filter-field">Metric
      <select id="filter-metric">
        <option value="">All metrics</option>
        <option value="uniform">uniform</option>
        <option value="line">line</option>
        <option value="tree">tree</option>
        <option value="general">general</option>
      </select>
    </label>
    <label class="filter-field">Init Mode
      <select id="filter-init">
        <option value="">All modes</option>
        <option value="colocated">colocated</option>
        <option value="distinct_nested">distinct_nested</option>
      </select>
    </label>
    <label class="filter-field">Tag
      <select id="filter-tag">
        <option value="">All tags</option>
        <option value="strict">strict</option>
        <option value="tie_dependent">tie_dependent</option>
        <option value="unchecked">unchecked</option>
      </select>
    </label>
    <label class="filter-field">Cycle
      <select id="filter-cycle">
        <option value="">All</option>
        <option value="yes">Cycle only</option>
        <option value="no">No cycle</option>
      </select>
    </label>
    {growth_filter}
    <label class="filter-field">Sort by
      <select id="sort-by">
        <option value="default">Default (Algo / Metric)</option>
        <option value="ratio-desc">Ratio ρ (High → Low)</option>
        <option value="delta-desc">Delta Δ (High → Low)</option>
        <option value="len-asc">Length |σ| (Short → Long)</option>
        <option value="len-desc">Length |σ| (Long → Short)</option>
        <option value="k-asc">k (Low → High)</option>
      </select>
    </label>
    <button id="filter-reset" type="button" class="btn btn-ghost">Reset</button>
  </div>"##,
        replayed.len(),
        replayed.len(),
        replayed.len()
    );

    // Precompute exact integer sort ranks for ratio and delta (zero floats in Rust).
    let ratio_strs: Vec<&str> = replayed
        .iter()
        .map(|rw| rw.witness.metrics.ratio.as_str())
        .collect();
    let delta_strs: Vec<&str> = replayed
        .iter()
        .map(|rw| rw.witness.metrics.additive_diff.as_str())
        .collect();
    let ratio_ranks = exact_rational_ranks(&ratio_strs);
    let delta_ranks = exact_rational_ranks(&delta_strs);

    let _ = writeln!(
        body,
        "  <div class=\"table-wrap\"><table id=\"witness-table\" class=\"data-table\">"
    );
    let _ = writeln!(body, "    <thead><tr>");
    let _ = writeln!(
        body,
        "      <th>Witness{}</th>",
        if has_growth { " &amp; Family" } else { "" }
    );
    let _ = writeln!(
        body,
        "      <th>Algo</th><th>Metric</th><th>k → k+1</th><th>Init</th><th>|σ|</th><th>Exact Costs</th><th>Ratio ρ</th><th>Delta Δ</th><th>Tag</th><th>Cycle</th><th>Open</th>"
    );
    let _ = writeln!(body, "    </tr></thead><tbody>");

    for (idx, rw) in replayed.iter().enumerate() {
        let w = rw.witness;
        let tag_str = match w.tie_break_tag {
            TieBreakTag::Strict => "strict",
            TieBreakTag::TieDependent => "tie_dependent",
            TieBreakTag::Unchecked => "unchecked",
        };
        let cycle_str = if w.cycle_detected { "yes" } else { "no" };
        let fam = suite.families.and_then(|f| f.get(&w.id));
        let growth = fam.map(|f| f.growth_class.as_str()).unwrap_or("");
        let search_blob = format!(
            "{} {} {} {} {} {}",
            w.id,
            w.algorithm,
            w.metric.kind,
            tag_str,
            growth,
            fam.map(|f| f.family_name.as_str()).unwrap_or("")
        )
        .to_ascii_lowercase();

        let row_cls = if rw.trace.is_anomaly {
            ""
        } else {
            " class=\"row-non-anomaly\""
        };
        let non_anom_badge = if !rw.trace.is_anomaly {
            " <span class=\"badge badge-danger\">NON-ANOMALY</span>"
        } else {
            ""
        };
        let fam_sub = if let Some(f) = fam {
            let growth_pill = if !f.growth_class.is_empty() {
                format!(
                    " <span class=\"pill pill-growth\">{}</span>",
                    escape_xml(&f.growth_class)
                )
            } else {
                String::new()
            };
            format!(
                "<div class=\"table-sub\">{} {growth_pill}</div>",
                format_markdown_inline_to_html(&f.short_name, None)
            )
        } else {
            String::new()
        };

        let tag_badge = match w.tie_break_tag {
            TieBreakTag::Strict => "<span class=\"pill pill-strict\">strict</span>",
            TieBreakTag::TieDependent => "<span class=\"pill pill-tie\">tie_dep</span>",
            TieBreakTag::Unchecked => "<span class=\"pill\">unchecked</span>",
        };
        let cyc_badge = if w.cycle_detected {
            "<span class=\"pill pill-cycle\">cycle</span>"
        } else {
            "<span class=\"muted\">—</span>"
        };

        let _ = writeln!(
            body,
            r##"      <tr{row_cls} data-idx="{idx}" data-algo="{}" data-metric="{}" data-init="{}" data-tag="{tag_str}" data-cycle="{cycle_str}" data-growth="{}" data-ratio-rank="{}" data-delta-rank="{}" data-len="{}" data-k="{}" data-search="{}">
        <td><a class="trace-link" href="traces/{}.html"><code>{}</code></a>{non_anom_badge}{fam_sub}</td>
        <td><code>{}</code></td>
        <td><code>{}</code> <span class="muted">(|M|={})</span></td>
        <td>{} → {}</td>
        <td><code>{}</code></td>
        <td>{}</td>
        <td><code>{}</code> → <code>{}</code></td>
        <td><strong><code>{}</code></strong></td>
        <td><code>{}</code></td>
        <td>{tag_badge}</td>
        <td>{cyc_badge}</td>
        <td class="cell-actions"><a class="btn btn-xs btn-primary" href="traces/{}.html">Step</a> <a class="btn btn-xs btn-ghost" href="witnesses/{}.json">JSON</a></td>
      </tr>"##,
            escape_xml(&w.algorithm),
            escape_xml(&w.metric.kind),
            w.init_mode,
            escape_xml(growth),
            ratio_ranks[idx],
            delta_ranks[idx],
            w.sequence.len(),
            w.k,
            escape_xml(&search_blob),
            escape_xml(&w.id),
            escape_xml(&w.id),
            escape_xml(&w.algorithm),
            escape_xml(&w.metric.kind),
            w.metric.n,
            w.k,
            w.k + 1,
            w.init_mode,
            w.sequence.len(),
            escape_xml(compact_str_rational(&w.metrics.cost_k)),
            escape_xml(compact_str_rational(&w.metrics.cost_k1)),
            escape_xml(&w.metrics.ratio),
            escape_xml(compact_str_rational(&w.metrics.additive_diff)),
            escape_xml(&w.id),
            escape_xml(&w.id),
        );
    }

    let _ = writeln!(body, "    </tbody></table></div>");
    let _ = writeln!(body, "</section>");
    let _ = writeln!(body, "</main>");

    wrap_html_document(
        &format!("{} — k-Server Anomalies", suite.title),
        asset_prefix,
        &body,
    )
}

fn render_discovery_matrix(replayed: &[ReplayedWitness<'_>]) -> String {
    let mut cell_map: BTreeMap<(&str, &str), (usize, String)> = BTreeMap::new();
    for rw in replayed {
        if !rw.trace.is_anomaly {
            continue;
        }
        let key = (
            rw.witness.algorithm.as_str(),
            rw.witness.metric.kind.as_str(),
        );
        let entry = cell_map
            .entry(key)
            .or_insert_with(|| (0, rw.witness.metrics.ratio.clone()));
        entry.0 += 1;
        if cmp_exact_rational_str(&rw.witness.metrics.ratio, &entry.1)
            == std::cmp::Ordering::Greater
        {
            entry.1 = rw.witness.metrics.ratio.clone();
        }
    }

    let mut out = String::new();
    let _ = writeln!(out, "<section class=\"section\">");
    let _ = writeln!(
        out,
        "  <div class=\"section-head\"><h2 class=\"section-title\">Discovery Matrix</h2><span class=\"muted\">Click any populated cell to filter the table below</span></div>"
    );
    let _ = writeln!(
        out,
        "  <div class=\"table-wrap\"><table class=\"matrix-table\">"
    );
    let _ = writeln!(
        out,
        "    <thead><tr><th>Algorithm</th><th>Uniform (K<sub>n</sub>)</th><th>1D Line</th><th>Tree / Star</th><th>General Metric</th></tr></thead><tbody>"
    );

    for algo in AlgorithmKind::all() {
        let a_str = algo.as_str();
        let _ = write!(out, "    <tr><th><code>{a_str}</code></th>");
        for fam in MetricFamily::all() {
            let f_str = fam.as_str();
            let applicable = match algo {
                AlgorithmKind::Fifo | AlgorithmKind::Lru => *fam == MetricFamily::Uniform,
                AlgorithmKind::LazyDc => matches!(fam, MetricFamily::Line | MetricFamily::Tree),
                _ => true,
            };
            if !applicable {
                let _ = write!(out, "<td class=\"matrix-na\">N/A</td>");
            } else if let Some((cnt, best)) = cell_map.get(&(a_str, f_str)) {
                let _ = write!(
                    out,
                    "<td><button type=\"button\" class=\"matrix-cell\" data-matrix-algo=\"{a_str}\" data-matrix-metric=\"{f_str}\"><span class=\"matrix-cnt\">{cnt}</span><span class=\"matrix-rho\">max ρ = {best}</span></button></td>"
                );
            } else {
                let _ = write!(out, "<td class=\"matrix-none\">None</td>");
            }
        }
        let _ = writeln!(out, "</tr>");
    }

    let _ = writeln!(out, "    </tbody></table></div>");
    let _ = writeln!(out, "</section>");
    out
}

fn render_families_page(
    suite: &SuiteSpec<'_>,
    families: &AnomalyFamiliesIndex,
    nav_items: &[(String, String)],
    is_multi_suite: bool,
    asset_prefix: &str,
) -> String {
    let mut body = String::with_capacity(families.raw_markdown.len() * 2 + 2048);
    body.push_str(&render_topbar(
        Some(suite.slug),
        nav_items,
        is_multi_suite,
        asset_prefix,
    ));
    let _ = writeln!(body, "<main class=\"container\">");
    if is_multi_suite {
        let _ = writeln!(
            body,
            "<div class=\"breadcrumbs\"><a href=\"{asset_prefix}index.html\">Overview</a> <span>/</span> <a href=\"index.html\">{}</a> <span>/</span> <span>Families Synthesis</span></div>",
            escape_xml(suite.short_title)
        );
    } else {
        let _ = writeln!(
            body,
            "<div class=\"breadcrumbs\"><a href=\"index.html\">{}</a> <span>/</span> <span>Families Synthesis</span></div>",
            escape_xml(suite.short_title)
        );
    }
    let _ = writeln!(body, "<article class=\"doc-card\">");
    body.push_str(&render_families_markdown_to_html(
        &families.raw_markdown,
        "",
    ));
    let _ = writeln!(body, "</article>");
    let _ = writeln!(body, "</main>");

    wrap_html_document(
        "Parameterized Belady-Like Anomaly Families — k-Server Anomalies",
        asset_prefix,
        &body,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_trace_page(
    suite: &SuiteSpec<'_>,
    rw: &ReplayedWitness<'_>,
    rationale: Option<&FamilyRationale>,
    prev_id: Option<&str>,
    next_id: Option<&str>,
    nav_items: &[(String, String)],
    is_multi_suite: bool,
    asset_prefix: &str,
) -> Result<String, String> {
    let w = rw.witness;
    let trace = &rw.trace;
    let bundle = render_interactive_svg_bundle(w, trace);

    let mut steps_payload = Vec::with_capacity(trace.rows.len());
    for (idx, row) in trace.rows.iter().enumerate() {
        let (cx, cyk, cyk1) = bundle
            .cost_chart_points
            .get(idx)
            .copied()
            .unwrap_or((0, 0, 0));
        let request_label = match row.request {
            None => "t = 0 (Init)".to_string(),
            Some(v) => match &trace.metric {
                MetricSpace::Line(line) => format!("req = v{v} (x={})", line.coord(v)),
                _ => format!("req = v{v}"),
            },
        };
        let badges = build_step_badges(trace, row);
        let border_state = if row.is_anomaly_origin {
            "origin"
        } else if row.is_penalty {
            "penalty"
        } else if row.is_first_diverge {
            "diverge"
        } else if row.is_advantage {
            "advantage"
        } else {
            "normal"
        };
        let detail_k = describe_snapshot_decision(trace, &row.side_k, row.request, w.k);
        let detail_k1 = describe_snapshot_decision(trace, &row.side_k1, row.request, w.k + 1);
        let summary_note = describe_step_comparison(trace, row, w.k);

        steps_payload.push(StepPayload {
            step: row.step,
            request: row.request,
            request_label,
            svg_k: bundle.step_svgs_k[idx].clone(),
            svg_k1: bundle.step_svgs_k1[idx].clone(),
            step_cost_k: compact_rational(row.side_k.step_cost()),
            step_cost_k1: compact_rational(row.side_k1.step_cost()),
            cum_cost_k: compact_rational(row.side_k.cum_cost()),
            cum_cost_k1: compact_rational(row.side_k1.cum_cost()),
            step_delta: signed_rational(&row.step_delta),
            cum_delta: signed_rational(&row.cum_delta),
            step_delta_sign: sign_i8(&row.step_delta),
            cum_delta_sign: sign_i8(&row.cum_delta),
            border_state,
            badges,
            detail_k,
            detail_k1,
            summary_note,
            chart_x: cx,
            chart_yk: cyk,
            chart_yk1: cyk1,
        });
    }

    let payload = TracePayload {
        id: w.id.clone(),
        k: w.k,
        total_steps: w.sequence.len(),
        first_diverge: trace.first_diverge_step,
        anomaly_origin: trace.anomaly_origin_step,
        cycle_start: trace.in_seq_cycle.map(|(s, _)| s),
        cycle_end: trace.in_seq_cycle.map(|(_, e)| e),
        block_repeat_cycle: trace.block_repeat_cycle,
        is_anomaly: trace.is_anomaly,
        steps: steps_payload,
    };
    let payload_json = serde_json::to_string(&payload)
        .map_err(|e| format!("failed to serialize trace payload for '{}': {e}", w.id))?
        .replace("</", "<\\/");

    let mut body = String::with_capacity(32 * 1024);
    body.push_str(&render_topbar(
        Some(suite.slug),
        nav_items,
        is_multi_suite,
        asset_prefix,
    ));

    // Shared SVG arrowhead marker definitions (emitted once per document, zero duplicate IDs).
    let _ = writeln!(
        body,
        "<svg class=\"svg-defs-holder\" width=\"0\" height=\"0\" aria-hidden=\"true\">{}</svg>",
        bundle.defs_svg
    );

    let _ = writeln!(body, "<main class=\"container trace-page\">");

    // Top breadcrumb + prev/next trace links
    let _ = writeln!(body, "<div class=\"trace-nav-row\">");
    if is_multi_suite {
        let _ = writeln!(
            body,
            "  <div class=\"breadcrumbs\"><a href=\"{asset_prefix}index.html\">Overview</a> <span>/</span> <a href=\"../index.html\">{}</a> <span>/</span> <code>{}</code></div>",
            escape_xml(suite.short_title),
            escape_xml(&w.id)
        );
    } else {
        let _ = writeln!(
            body,
            "  <div class=\"breadcrumbs\"><a href=\"../index.html\">{}</a> <span>/</span> <code>{}</code></div>",
            escape_xml(suite.short_title),
            escape_xml(&w.id)
        );
    }
    let _ = write!(body, "  <div class=\"trace-pager\">");
    if let Some(pid) = prev_id {
        let _ = write!(
            body,
            "<a class=\"btn btn-xs btn-ghost\" href=\"{}.html\" title=\"{}\">← Prev Trace</a>",
            escape_xml(pid),
            escape_xml(pid)
        );
    }
    if let Some(nid) = next_id {
        let _ = write!(
            body,
            "<a class=\"btn btn-xs btn-ghost\" href=\"{}.html\" title=\"{}\">Next Trace →</a>",
            escape_xml(nid),
            escape_xml(nid)
        );
    }
    let _ = writeln!(
        body,
        "<a class=\"btn btn-xs btn-secondary\" href=\"../witnesses/{}.json\" download>Download JSON</a></div>",
        escape_xml(&w.id)
    );
    let _ = writeln!(body, "</div>");

    // Non-anomaly alert banner (§6.5)
    if !trace.is_anomaly {
        let _ = writeln!(
            body,
            r##"<div class="alert-non-anomaly" role="alert">
  <strong>NON-ANOMALY (cost<sub>k+1</sub> ≤ cost<sub>k</sub>):</strong> Exact deterministic replay confirmed <code>cost_k = {}</code> vs. <code>cost_k1 = {}</code> (<code>Δ = {}</code>). Rendered for diagnostic inspection only.
</div>"##,
            escape_xml(&w.metrics.cost_k),
            escape_xml(&w.metrics.cost_k1),
            escape_xml(&w.metrics.additive_diff)
        );
    }

    // Trace header card
    let algo_display = match trace.algorithm {
        AlgorithmKind::Balance => "balance (α = 1)",
        AlgorithmKind::Balance2 => "balance2 (α = 2)",
        other => other.as_str(),
    };
    let tag_str = match w.tie_break_tag {
        TieBreakTag::Strict => "strict",
        TieBreakTag::TieDependent => "tie_dependent",
        TieBreakTag::Unchecked => "unchecked",
    };
    let cycle_desc = if let Some((cs, ce)) = trace.in_seq_cycle {
        format!("in-sequence (t={cs}..t={ce})")
    } else if trace.block_repeat_cycle {
        "positive-Δ on block repeat".to_string()
    } else {
        "none".to_string()
    };
    let title_text = rationale
        .map(|r| format_markdown_inline_to_html(&r.family_name, None))
        .unwrap_or_else(|| format!("<code>{}</code>", escape_xml(&w.id)));

    let _ = writeln!(
        body,
        r##"<section class="trace-header-card">
  <div class="trace-title-row">
    <div>
      <h1 class="trace-title">{title_text}</h1>
      <div class="trace-meta">
        <span>ID: <code>{}</code></span>
        <span>Algo: <strong>{}</strong></span>
        <span>Metric: <strong>{}</strong> (|M|={})</span>
        <span>Servers: <strong>k={} → {}</strong></span>
        <span>Init: <code>{}</code></span>
        <span>Tag: <code>{tag_str}</code></span>
        <span>Cycle: <code>{}</code></span>
        <span>Seed: <code>{}</code></span>
      </div>
    </div>
    <div class="trace-kpis">
      <div class="mini-kpi"><span class="mini-lbl">Cost k</span><strong class="text-k">{}</strong></div>
      <div class="mini-kpi"><span class="mini-lbl">Cost k+1</span><strong class="text-k1">{}</strong></div>
      <div class="mini-kpi"><span class="mini-lbl">Ratio ρ</span><strong>{}</strong></div>
      <div class="mini-kpi"><span class="mini-lbl">Delta Δ</span><strong class="{}">{}</strong></div>
      <div class="mini-kpi"><span class="mini-lbl">Length |σ|</span><strong>{}</strong></div>
    </div>
  </div>"##,
        escape_xml(&w.id),
        escape_xml(algo_display),
        escape_xml(&w.metric.kind),
        w.metric.n,
        w.k,
        w.k + 1,
        w.init_mode,
        escape_xml(&cycle_desc),
        w.seed,
        escape_xml(compact_str_rational(&w.metrics.cost_k)),
        escape_xml(compact_str_rational(&w.metrics.cost_k1)),
        escape_xml(&w.metrics.ratio),
        if trace.is_anomaly {
            "text-k1"
        } else {
            "text-good"
        },
        escape_xml(compact_str_rational(&w.metrics.additive_diff)),
        w.sequence.len()
    );

    // Metric geometry summary + Legend row
    body.push_str(&render_metric_geometry_strip(&trace.metric));
    body.push_str(&render_legend_strip(w, trace));
    let _ = writeln!(body, "</section>");

    // Interactive Playback Control Bar
    let mut milestone_btns = String::new();
    if let Some(d) = trace.first_diverge_step {
        let _ = write!(
            milestone_btns,
            "<button type=\"button\" class=\"btn btn-xs btn-amber\" data-jump-step=\"{d}\">Diverge (t={d})</button>"
        );
    }
    if let Some(o) = trace.anomaly_origin_step {
        let _ = write!(
            milestone_btns,
            "<button type=\"button\" class=\"btn btn-xs btn-danger\" data-jump-step=\"{o}\">Anomaly Origin (t={o})</button>"
        );
    }
    if let Some((cs, ce)) = trace.in_seq_cycle {
        let _ = write!(
            milestone_btns,
            "<button type=\"button\" class=\"btn btn-xs btn-purple\" data-jump-step=\"{cs}\">Cycle Start (t={cs})</button>"
        );
        let _ = write!(
            milestone_btns,
            "<button type=\"button\" class=\"btn btn-xs btn-purple\" data-jump-step=\"{ce}\">Cycle End (t={ce})</button>"
        );
    } else if trace.block_repeat_cycle {
        milestone_btns.push_str("<span class=\"badge badge-cycle\">Cycle on block repeat</span>");
    }

    let _ = writeln!(
        body,
        r##"<section class="controls-card" aria-label="Playback controls">
  <div class="controls-row">
    <div class="btn-group">
      <button id="btn-first" type="button" class="btn btn-sm btn-ghost" title="Jump to t=0 (Home)">⏮ t=0</button>
      <button id="btn-prev" type="button" class="btn btn-sm btn-secondary" title="Previous step (←)">◀ Prev</button>
      <button id="btn-play" type="button" class="btn btn-sm btn-primary" title="Play / Pause (Space)">▶ Play</button>
      <button id="btn-next" type="button" class="btn btn-sm btn-secondary" title="Next step (→)">Next ▶</button>
      <button id="btn-last" type="button" class="btn btn-sm btn-ghost" title="Jump to final step (End)">t={} ⏭</button>
    </div>
    <label class="speed-control">Speed
      <select id="play-speed" aria-label="Playback speed">
        <option value="1400">0.5×</option>
        <option value="800" selected>1×</option>
        <option value="420">2×</option>
        <option value="200">4×</option>
      </select>
    </label>
    <div class="step-readout">
      <strong id="step-counter">Step 0 / {}</strong>
      <span id="step-req-badge" class="req-pill">t = 0 (Init)</span>
    </div>
    <div class="milestone-group">{milestone_btns}</div>
  </div>
  <div class="scrubber-row">
    <input id="step-slider" type="range" min="0" max="{}" value="0" aria-label="Trace step scrubber"/>
    <span class="kbd-hint">Keys: <code>←</code>/<code>→</code> step · <code>Space</code> play · <code>Home</code>/<code>End</code> · <code>D</code> diverge · <code>A</code> anomaly origin</span>
  </div>
</section>"##,
        w.sequence.len(),
        w.sequence.len(),
        w.sequence.len()
    );

    // Side-by-side Metric-Embedded Stage (k vs k+1)
    let init_svg_k = bundle.step_svgs_k.first().map(String::as_str).unwrap_or("");
    let init_svg_k1 = bundle
        .step_svgs_k1
        .first()
        .map(String::as_str)
        .unwrap_or("");
    let _ = writeln!(
        body,
        r##"<section id="stage-grid" class="stage-grid state-normal">
  <div class="stage-card">
    <div class="stage-card-head">
      <h2>k = {} Servers</h2>
      <div class="stage-costs">
        <span>Step: <strong id="k-step-cost">+0</strong></span>
        <span>Cum: <strong id="k-cum-cost" class="text-k">0</strong></span>
      </div>
    </div>
    <svg id="stage-k" class="stage-svg" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {} {}" role="img" aria-label="k-server configuration snapshot">
      <g id="frame-k">{init_svg_k}</g>
    </svg>
    <p id="detail-k" class="stage-detail"></p>
  </div>
  <div class="stage-card">
    <div class="stage-card-head">
      <h2>k + 1 = {} Servers</h2>
      <div class="stage-costs">
        <span>Step: <strong id="k1-step-cost">+0</strong></span>
        <span>Cum: <strong id="k1-cum-cost" class="text-k1">0</strong></span>
      </div>
    </div>
    <svg id="stage-k1" class="stage-svg" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {} {}" role="img" aria-label="(k+1)-server configuration snapshot">
      <g id="frame-k1">{init_svg_k1}</g>
    </svg>
    <p id="detail-k1" class="stage-detail"></p>
  </div>
</section>"##,
        w.k,
        bundle.cell_w,
        bundle.cell_h,
        w.k + 1,
        bundle.cell_w,
        bundle.cell_h
    );

    // Current-Step Decision Diff & Live Cost Strip
    let _ = writeln!(
        body,
        r##"<section class="step-summary-card">
  <div class="step-summary-top">
    <div id="step-badges" class="badge-row"></div>
    <div class="delta-readout">
      <span>Step δ<sub>t</sub>: <strong id="step-delta">0</strong></span>
      <span>Running Δ(t): <strong id="cum-delta">0</strong></span>
    </div>
  </div>
  <p id="step-summary-note" class="step-summary-note"></p>
</section>"##
    );

    // Synchronized Interactive Cumulative Cost Chart + Request Timeline Chips
    let _ = writeln!(body, "<section class=\"timeline-card\">");
    let _ = writeln!(
        body,
        "  <div class=\"cost-chart-wrap\">{}</div>",
        bundle.cost_chart_svg
    );
    let _ = writeln!(
        body,
        "  <div class=\"timeline-head\"><span>Request Sequence Timeline</span><span class=\"muted\">Click any step chip to jump directly</span></div>"
    );
    let _ = writeln!(
        body,
        "  <div id=\"timeline-chips\" class=\"timeline-chips\">"
    );
    for row in &trace.rows {
        let mut cls = String::from("t-chip");
        if row.step == 0 {
            cls.push_str(" active");
        }
        if row.is_anomaly_origin {
            cls.push_str(" chip-origin");
        } else if row.is_penalty {
            cls.push_str(" chip-penalty");
        } else if row.is_first_diverge {
            cls.push_str(" chip-diverge");
        } else if row.is_advantage {
            cls.push_str(" chip-save");
        }
        if let Some((cs, ce)) = trace.in_seq_cycle
            && row.step >= cs
            && row.step <= ce
        {
            cls.push_str(" chip-cycle");
        }
        let chip_txt = match row.request {
            None => "t0:Init".to_string(),
            Some(v) => format!("t{}:v{v}", row.step),
        };
        let _ = writeln!(
            body,
            "    <button type=\"button\" class=\"{cls}\" data-step=\"{}\">{chip_txt}</button>",
            row.step
        );
    }
    let _ = writeln!(body, "  </div>");
    let _ = writeln!(body, "</section>");

    // Optional LLM Rationale & Family Context Panel
    if let Some(rat) = rationale {
        body.push_str(&render_rationale_panel(rat));
    }

    // Embedded exact JSON payload (offline-compatible, zero fetch/CORS issues)
    let _ = writeln!(
        body,
        "<script id=\"trace-data\" type=\"application/json\">{payload_json}</script>"
    );
    let _ = writeln!(body, "</main>");

    Ok(wrap_html_document(
        &format!("{} — Interactive Trace", w.id),
        asset_prefix,
        &body,
    ))
}

fn render_metric_geometry_strip(metric: &MetricSpace) -> String {
    let mut out = String::new();
    match metric {
        MetricSpace::Line(line) => {
            let coords: Vec<String> = line
                .coordinates()
                .iter()
                .enumerate()
                .map(|(i, x)| format!("v{i}={x}"))
                .collect();
            let _ = writeln!(
                out,
                "<div class=\"geom-strip\"><strong>1D Line Coordinates:</strong> <code>{}</code></div>",
                escape_xml(&coords.join(", "))
            );
        }
        MetricSpace::Tree(tree) => {
            let edges: Vec<String> = tree
                .edges()
                .iter()
                .map(|(u, v, w)| format!("(v{u}–v{v}: w={w})"))
                .collect();
            let _ = writeln!(
                out,
                "<div class=\"geom-strip\"><strong>Weighted Tree Edges:</strong> <code>{}</code></div>",
                escape_xml(&edges.join(", "))
            );
        }
        MetricSpace::Uniform(u) => {
            let _ = writeln!(
                out,
                "<div class=\"geom-strip\"><strong>Uniform Metric K<sub>{}</sub>:</strong> all pairwise distances <code>d(u, v) = 1</code> for <code>u ≠ v</code></div>",
                u.num_vertices()
            );
        }
        MetricSpace::General(g) => {
            let n = g.num_vertices();
            let _ = write!(
                out,
                "<details class=\"geom-details\"><summary><strong>General Metric Exact Distance Matrix (|M|={n})</strong></summary><div class=\"table-wrap\"><table class=\"dist-matrix\"><thead><tr><th>d(u,v)</th>"
            );
            for v in 0..n {
                let _ = write!(out, "<th>v{v}</th>");
            }
            let _ = write!(out, "</tr></thead><tbody>");
            for u in 0..n {
                let _ = write!(out, "<tr><th>v{u}</th>");
                for v in 0..n {
                    let _ = write!(out, "<td>{}</td>", g.dist(u, v));
                }
                let _ = write!(out, "</tr>");
            }
            let _ = writeln!(out, "</tbody></table></div></details>");
        }
    }
    out
}

fn render_legend_strip(witness: &Witness, trace: &VisualTrace) -> String {
    let mut out = String::from("<div class=\"legend-strip\">");
    for s in 0..=witness.k {
        let color = SERVER_COLORS[s % SERVER_COLORS.len()];
        let is_extra = s == witness.k;
        let extra_cls = if is_extra { " srv-extra" } else { "" };
        let extra_lbl = if is_extra { " (extra)" } else { "" };
        let _ = write!(
            out,
            "<span class=\"legend-item\"><span class=\"srv-chip{extra_cls}\" style=\"background:{color}\">s{s}</span>{extra_lbl}</span>"
        );
    }
    out.push_str(
        "<span class=\"legend-item\"><span class=\"req-dot\"></span>request r<sub>t</sub></span>",
    );
    if trace.algorithm == AlgorithmKind::LazyDc {
        out.push_str(
            "<span class=\"legend-item\"><span class=\"virt-dot\"></span>virtual v<sub>i</sub></span>",
        );
    }
    out.push_str("<span class=\"badge badge-warn\">DIVERGE</span>");
    out.push_str("<span class=\"badge badge-penalty\">PENALTY</span>");
    out.push_str("<span class=\"badge badge-origin\">ANOMALY ORIGIN</span>");
    if witness.cycle_detected {
        out.push_str("<span class=\"badge badge-cycle\">CYCLE</span>");
    }
    out.push_str("</div>");
    out
}

fn render_rationale_panel(rat: &FamilyRationale) -> String {
    let mut out = String::with_capacity(2048);
    let _ = writeln!(out, "<section class=\"rationale-card\">");
    let _ = writeln!(out, "  <div class=\"rationale-head\">");
    let _ = writeln!(out, "    <div>");
    let _ = writeln!(
        out,
        "      <div class=\"rationale-eyebrow\">LLM Input Family Rationale</div>"
    );
    let _ = writeln!(
        out,
        "      <h2>{}</h2>",
        format_markdown_inline_to_html(&rat.family_name, None)
    );
    let _ = writeln!(out, "    </div>");
    let _ = write!(out, "    <div class=\"rationale-tags\">");
    if !rat.growth_class.is_empty() {
        let _ = write!(
            out,
            "<span class=\"pill pill-growth\">{}</span>",
            escape_xml(&rat.growth_class)
        );
    }
    if !rat.asymptotic_summary.is_empty() {
        let _ = write!(
            out,
            "<span class=\"pill pill-math\">{}</span>",
            format_markdown_inline_to_html(&rat.asymptotic_summary, None)
        );
    }
    let _ = writeln!(
        out,
        "<a class=\"btn btn-xs btn-secondary\" href=\"../families.html#family-{}\">Full Synthesis →</a></div>",
        escape_xml(&rat.witness_id)
    );
    let _ = writeln!(out, "  </div>");

    // Highlight mathematical rationale first when present.
    if let Some(ref text) = rat.rationale {
        let _ = writeln!(
            out,
            "  <div class=\"rationale-highlight\"><h3>Why the Anomaly Occurs</h3><p>{}</p></div>",
            format_markdown_block_inline(text, None)
        );
    }

    // Section-level mathematical context (e.g., Harmonic non-cycle absorption proof or unbounded-cycle notes).
    if let Some(ref ctx) = rat.section_context {
        let _ = writeln!(
            out,
            "  <div class=\"rationale-context\"><h3>Family Analysis Context</h3><div>{}</div></div>",
            format_markdown_block_inline(ctx, None)
        );
    }

    // Structured parameterized rules & exact cost behavior
    let other_details: Vec<&(String, String)> = rat
        .details
        .iter()
        .filter(|(lbl, _)| !lbl.to_ascii_lowercase().contains("rationale"))
        .collect();
    if !other_details.is_empty() {
        let _ = writeln!(out, "  <dl class=\"rationale-grid\">");
        for (lbl, body_md) in other_details {
            let _ = writeln!(
                out,
                "    <div class=\"rationale-item\"><dt>{}</dt><dd>{}</dd></div>",
                format_markdown_inline_to_html(lbl, None),
                format_markdown_block_inline(body_md, None)
            );
        }
        let _ = writeln!(out, "  </dl>");
    }

    let _ = writeln!(out, "</section>");
    out
}

fn build_step_badges(trace: &VisualTrace, row: &StepRow) -> Vec<BadgePayload> {
    let mut badges = Vec::new();
    if row.step == 0 {
        badges.push(BadgePayload {
            kind: "init",
            label: "INIT".to_string(),
        });
        return badges;
    }
    if row.is_anomaly_origin {
        badges.push(BadgePayload {
            kind: "origin",
            label: "ANOMALY ORIGIN (Δ > 0)".to_string(),
        });
    }
    if row.is_first_diverge {
        badges.push(BadgePayload {
            kind: "diverge",
            label: "FIRST DIVERGENCE".to_string(),
        });
    }
    if row.is_penalty {
        badges.push(BadgePayload {
            kind: "penalty",
            label: format!("PENALTY +{}", compact_rational(&row.step_delta)),
        });
    } else if row.is_advantage {
        badges.push(BadgePayload {
            kind: "save",
            label: format!("SAVE {}", compact_rational(&row.step_delta)),
        });
    }
    if let Some((cs, ce)) = trace.in_seq_cycle {
        if row.step == cs {
            badges.push(BadgePayload {
                kind: "cycle",
                label: "CYCLE START".to_string(),
            });
        } else if row.step == ce {
            badges.push(BadgePayload {
                kind: "cycle",
                label: "CYCLE END".to_string(),
            });
        } else if row.step > cs && row.step < ce {
            badges.push(BadgePayload {
                kind: "cycle",
                label: "IN CYCLE".to_string(),
            });
        }
    }
    badges
}

fn describe_snapshot_decision(
    trace: &VisualTrace,
    snapshot: &SnapshotState,
    request: Option<usize>,
    num_servers: usize,
) -> String {
    match snapshot {
        SnapshotState::Deterministic(det) => {
            describe_det_decision(trace, det, request, num_servers)
        }
        SnapshotState::Harmonic(harm) => describe_harmonic_decision(harm, request, num_servers),
    }
}

fn describe_det_decision(
    trace: &VisualTrace,
    det: &DetSnapshot,
    request: Option<usize>,
    num_servers: usize,
) -> String {
    let Some(req) = request else {
        let base = format!(
            "Initial {num_servers}-server placement: [{}].",
            det.servers
                .iter()
                .enumerate()
                .map(|(i, v)| format!("s{i}@v{v}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        return match &det.annotation {
            AlgoStepAnnotation::Paging { slots_ordered, .. } => format!(
                "{base} Cache queue (old→new): [{}].",
                slots_ordered
                    .iter()
                    .map(|&(slot, v, occ)| {
                        if occ {
                            format!("s{slot}:v{v}")
                        } else {
                            format!("s{slot}:∅")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            AlgoStepAnnotation::Balance { alpha, .. } => {
                format!(
                    "{base} All cumulative costs c_i = 0 (α = {}).",
                    compact_ratio(*alpha)
                )
            }
            _ => base,
        };
    };

    let move_phrase = if det.is_hit {
        format!("HIT at v{req} (cost +0).")
    } else if let (Some(s), Some(from)) = (det.moved_server, det.moved_from) {
        format!(
            "Moved s{s}: v{from} → v{req} (cost +{}).",
            compact_rational(&det.step_cost)
        )
    } else {
        format!("Cost +{}.", compact_rational(&det.step_cost))
    };

    match &det.annotation {
        AlgoStepAnnotation::Greedy { distances, tied } => {
            if distances.is_empty() {
                format!("Greedy lazy {move_phrase}")
            } else {
                let d_list = distances
                    .iter()
                    .enumerate()
                    .map(|(i, d)| format!("s{i}={d}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let tie = if *tied { " [tie → lowest index]" } else { "" };
                format!("{move_phrase} Distances d(s_i, v{req}): [{d_list}]{tie}.")
            }
        }
        AlgoStepAnnotation::Paging {
            slots_ordered,
            action,
        } => {
            let act = match action {
                PagingAction::Init => "Init".to_string(),
                PagingAction::Hit => format!("HIT at v{req} (no eviction)"),
                PagingAction::FillEmpty { slot } => {
                    format!("MISS at v{req}: filled empty slot s{slot} (cost +1)")
                }
                PagingAction::Evict {
                    slot,
                    evicted_vertex,
                } => format!(
                    "MISS at v{req}: evicted oldest s{slot} (dropped v{evicted_vertex}, cost +1)"
                ),
            };
            let q = slots_ordered
                .iter()
                .map(|&(slot, v, occ)| {
                    if occ {
                        format!("s{slot}:v{v}")
                    } else {
                        format!("s{slot}:∅")
                    }
                })
                .collect::<Vec<_>>()
                .join(" → ");
            format!("{act}. Queue (old→new): [{q}].")
        }
        AlgoStepAnnotation::LazyDcLine {
            virtual_pos,
            arrived_virtual,
            tied,
            ..
        } => {
            let v_list = virtual_pos
                .iter()
                .enumerate()
                .map(|(i, &r)| format!("v{i}={}", compact_ratio(r)))
                .collect::<Vec<_>>()
                .join(", ");
            let arr = arrived_virtual
                .map(|i| {
                    format!(
                        " Virtual v{i} arrived first{}.",
                        if *tied { " [tie]" } else { "" }
                    )
                })
                .unwrap_or_default();
            format!("{move_phrase}{arr} Virtual positions: [{v_list}].")
        }
        AlgoStepAnnotation::LazyDcTree {
            virtual_pos,
            arrived_virtual,
            tied,
            ..
        } => {
            let tree = trace.metric.as_tree();
            let v_list = virtual_pos
                .iter()
                .enumerate()
                .map(|(i, &p)| format!("v{i}={}", format_tree_point(tree, p)))
                .collect::<Vec<_>>()
                .join(", ");
            let arr = arrived_virtual
                .map(|i| {
                    format!(
                        " Virtual v{i} arrived first{}.",
                        if *tied { " [tie]" } else { "" }
                    )
                })
                .unwrap_or_default();
            format!("{move_phrase}{arr} Virtual positions: [{v_list}].")
        }
        AlgoStepAnnotation::Balance {
            alpha,
            cum_costs,
            candidate_scores,
            tied,
        } => {
            let c_str = cum_costs
                .iter()
                .enumerate()
                .map(|(i, c)| format!("c{i}={c}"))
                .collect::<Vec<_>>()
                .join(", ");
            if candidate_scores.is_empty() {
                format!("{move_phrase} Cumulative costs: [{c_str}].")
            } else {
                let sc_str = candidate_scores
                    .iter()
                    .enumerate()
                    .map(|(i, &sc)| format!("s{i}={}", compact_ratio(sc)))
                    .collect::<Vec<_>>()
                    .join(", ");
                let tie = if *tied { " [tie → lowest index]" } else { "" };
                format!(
                    "{move_phrase} Scores c+{}d: [{sc_str}]{tie}. Updated c: [{c_str}].",
                    compact_ratio(*alpha)
                )
            }
        }
        AlgoStepAnnotation::Wfa {
            candidate_scores,
            tied,
        } => {
            if candidate_scores.is_empty() {
                format!("WFA lazy {move_phrase} Work function updated.")
            } else {
                let sc_str = candidate_scores
                    .iter()
                    .enumerate()
                    .map(|(i, d)| format!("s{i}={d}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let tie = if *tied { " [tie → lowest index]" } else { "" };
                format!("{move_phrase} Candidate w+d scores: [{sc_str}]{tie}.")
            }
        }
    }
}

fn describe_harmonic_decision(
    harm: &HarmonicSnapshot,
    request: Option<usize>,
    num_servers: usize,
) -> String {
    let top: Vec<String> = harm
        .distribution
        .iter()
        .take(4)
        .map(|(cfg, p)| format!("{cfg:?}: {}", compact_rational(p)))
        .collect();
    let extra = if harm.distribution.len() > 4 {
        format!(" (+{} more)", harm.distribution.len() - 4)
    } else {
        String::new()
    };
    match request {
        None => format!(
            "Initial {num_servers}-server distribution: {}{extra}.",
            top.join(" | ")
        ),
        Some(req) => format!(
            "Request v{req}: E[step cost] = +{}. Top reachable configs: {}{extra}.",
            compact_rational(&harm.step_cost),
            top.join(" | ")
        ),
    }
}

fn describe_step_comparison(trace: &VisualTrace, row: &StepRow, k: usize) -> String {
    let Some(req) = row.request else {
        return format!(
            "Initial state before serving requests (k = {k} vs. k + 1 = {}). Step forward to inspect each request.",
            k + 1
        );
    };
    let mut parts = Vec::new();
    if row.is_anomaly_origin {
        parts.push(format!(
            "Anomaly origin at t = {} (req = v{req}): cumulative cost of k+1 exceeds k for the first time (Δ = {}).",
            row.step,
            signed_rational(&row.cum_delta)
        ));
    } else if row.is_penalty {
        parts.push(format!(
            "Penalty step at t = {} (req = v{req}): the (k+1)-server instance pays {} more than k servers.",
            row.step,
            compact_rational(&row.step_delta)
        ));
    } else if row.is_advantage {
        parts.push(format!(
            "Advantage step at t = {} (req = v{req}): the (k+1)-server instance saves {} compared to k servers.",
            row.step,
            compact_rational(&(-&row.step_delta))
        ));
    } else {
        parts.push(format!(
            "Equal step cost at t = {} (req = v{req}): both instances pay +{}.",
            row.step,
            compact_rational(row.side_k.step_cost())
        ));
    }
    if row.is_first_diverge {
        parts.push(
            "This is the earliest step where the (k+1)-server trajectory diverges from k servers."
                .to_string(),
        );
    }
    if let Some((cs, ce)) = trace.in_seq_cycle {
        if row.step == cs {
            parts.push(format!(
                "Positive-Δ repeating state cycle begins here (closes at t = {ce})."
            ));
        } else if row.step == ce {
            parts.push(format!("Joint state matches t = {cs} with strictly larger cumulative Δ — repeating this block increases Δ without bound."));
        }
    }
    parts.join(" ")
}

fn sign_i8(r: &num_rational::BigRational) -> i8 {
    if r.is_positive() {
        1
    } else if r.is_negative() {
        -1
    } else {
        0
    }
}

fn compact_str_rational(s: &str) -> &str {
    s.strip_suffix("/1").unwrap_or(s)
}

fn wrap_html_document(title: &str, asset_prefix: &str, body: &str) -> String {
    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8"/>
  <meta name="viewport" content="width=device-width, initial-scale=1"/>
  <title>{}</title>
  <link rel="stylesheet" href="{asset_prefix}assets/viewer.css"/>
</head>
<body>
{body}
  <footer class="site-footer">
    <div class="container footer-inner">
      <span>Generated by <strong>k-server-anomalies</strong> (exact integer / rational arithmetic, zero external CDNs).</span>
    </div>
  </footer>
  <script src="{asset_prefix}assets/viewer.js"></script>
</body>
</html>
"##,
        escape_xml(title)
    )
}

fn write_file_str(path: &Path, content: &str) -> Result<(), String> {
    fs::write(path, content).map_err(|e| format!("failed to write '{}': {e}", path.display()))
}

/// Helper verifying whether a witness list has any non-anomaly entries.
pub fn count_non_anomalies(witnesses: &[Witness]) -> usize {
    witnesses.iter().filter(|w| !witness_is_anomaly(w)).count()
}

const VIEWER_CSS: &str = r##":root {
  --bg: #f8fafc;
  --surface: #ffffff;
  --surface-alt: #f1f5f9;
  --border: #cbd5e1;
  --border-soft: #e2e8f0;
  --ink: #0f172a;
  --muted: #475569;
  --k-blue: #2563eb;
  --k1-red: #dc2626;
  --origin-red: #991b1b;
  --amber: #d97706;
  --green: #15803d;
  --purple: #7c3aed;
  --radius: 10px;
  --shadow: 0 1px 3px rgba(15, 23, 42, 0.06), 0 1px 2px rgba(15, 23, 42, 0.04);
  --font-sans: ui-sans-serif, system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  --font-mono: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
}
* { box-sizing: border-box; }
body {
  margin: 0;
  background: var(--bg);
  color: var(--ink);
  font-family: var(--font-sans);
  line-height: 1.5;
  -webkit-font-smoothing: antialiased;
}
a { color: var(--k-blue); text-decoration: none; }
a:hover { text-decoration: underline; }
code {
  font-family: var(--font-mono);
  font-size: 0.88em;
  background: var(--surface-alt);
  padding: 0.1em 0.35em;
  border-radius: 4px;
}
.svg-defs-holder { position: absolute; width: 0; height: 0; overflow: hidden; }
.container { max-width: 1240px; margin: 0 auto; padding: 1.25rem 1.25rem 2.5rem; }
.topbar {
  background: #0f172a;
  color: #f8fafc;
  border-bottom: 1px solid #1e293b;
  position: sticky;
  top: 0;
  z-index: 40;
}
.topbar-inner {
  max-width: 1240px;
  margin: 0 auto;
  padding: 0.65rem 1.25rem;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 1rem;
  flex-wrap: wrap;
}
.brand {
  color: #ffffff;
  font-weight: 700;
  font-size: 1rem;
  display: inline-flex;
  align-items: center;
  gap: 0.5rem;
}
.brand:hover { text-decoration: none; opacity: 0.92; }
.brand-mark {
  background: var(--k1-red);
  color: #fff;
  font-family: var(--font-mono);
  font-size: 0.78rem;
  padding: 0.15rem 0.42rem;
  border-radius: 5px;
}
.topbar-nav { display: flex; gap: 0.35rem; flex-wrap: wrap; }
.nav-link {
  color: #cbd5e1;
  padding: 0.35rem 0.7rem;
  border-radius: 6px;
  font-size: 0.88rem;
  font-weight: 500;
}
.nav-link:hover { background: #1e293b; color: #fff; text-decoration: none; }
.nav-link.active { background: #2563eb; color: #fff; }
.breadcrumbs {
  font-size: 0.86rem;
  color: var(--muted);
  margin-bottom: 0.75rem;
  display: flex;
  align-items: center;
  gap: 0.4rem;
  flex-wrap: wrap;
}
.hero {
  background: var(--surface);
  border: 1px solid var(--border-soft);
  border-radius: var(--radius);
  padding: 1.75rem;
  box-shadow: var(--shadow);
  margin-bottom: 1.5rem;
}
.hero-eyebrow {
  font-size: 0.78rem;
  font-weight: 700;
  letter-spacing: 0.06em;
  text-transform: uppercase;
  color: var(--k-blue);
  margin-bottom: 0.35rem;
}
.hero h1 { margin: 0 0 0.65rem; font-size: 1.85rem; line-height: 1.2; }
.hero-sub { margin: 0 0 1.2rem; color: var(--muted); max-width: 78ch; }
.kpi-row {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(150px, 1fr));
  gap: 0.75rem;
}
.kpi {
  background: var(--bg);
  border: 1px solid var(--border-soft);
  border-radius: 8px;
  padding: 0.75rem 0.9rem;
}
.kpi-val { font-size: 1.35rem; font-weight: 700; line-height: 1.2; }
.kpi-lbl { font-size: 0.78rem; color: var(--muted); margin-top: 0.2rem; }
.section { margin-top: 1.5rem; }
.section-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 1rem;
  flex-wrap: wrap;
  margin-bottom: 0.75rem;
}
.section-title { margin: 0 0 0.75rem; font-size: 1.2rem; }
.section-head .section-title { margin-bottom: 0; }
.muted { color: var(--muted); font-size: 0.9rem; }
.suite-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(300px, 1fr));
  gap: 1rem;
}
.suite-card, .guide-card, .suite-header, .trace-header-card, .controls-card, .step-summary-card, .timeline-card, .rationale-card, .doc-card {
  background: var(--surface);
  border: 1px solid var(--border-soft);
  border-radius: var(--radius);
  padding: 1.15rem 1.25rem;
  box-shadow: var(--shadow);
}
.suite-card { display: flex; flex-direction: column; gap: 0.65rem; }
.suite-card h3 { margin: 0; font-size: 1.12rem; }
.suite-card-top { display: flex; align-items: center; gap: 0.45rem; flex-wrap: wrap; }
.suite-tag {
  font-size: 0.74rem;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  background: #eff6ff;
  color: var(--k-blue);
  padding: 0.18rem 0.5rem;
  border-radius: 999px;
}
.suite-desc { margin: 0; font-size: 0.9rem; color: var(--muted); flex: 1; }
.suite-stats {
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 0.5rem;
  margin: 0.25rem 0;
  padding: 0.65rem;
  background: var(--bg);
  border-radius: 8px;
}
.suite-stats dt { font-size: 0.72rem; color: var(--muted); text-transform: uppercase; }
.suite-stats dd { margin: 0.1rem 0 0; font-weight: 700; font-size: 0.95rem; }
.suite-actions { display: flex; gap: 0.5rem; flex-wrap: wrap; margin-top: 0.25rem; }
.guide-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
  gap: 1rem;
}
.guide-card h4 { margin: 0 0 0.4rem; font-size: 0.98rem; }
.guide-card p { margin: 0; font-size: 0.88rem; color: var(--muted); }
.btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 0.35rem;
  font-family: var(--font-sans);
  font-size: 0.88rem;
  font-weight: 600;
  padding: 0.48rem 0.88rem;
  border-radius: 7px;
  border: 1px solid transparent;
  cursor: pointer;
  transition: background 0.12s ease, border-color 0.12s ease;
  text-decoration: none;
}
.btn:hover { text-decoration: none; }
.btn:disabled { opacity: 0.45; cursor: not-allowed; }
.btn-sm { padding: 0.36rem 0.72rem; font-size: 0.84rem; }
.btn-xs { padding: 0.22rem 0.52rem; font-size: 0.78rem; border-radius: 5px; }
.btn-primary { background: var(--k-blue); color: #fff; }
.btn-primary:hover:not(:disabled) { background: #1d4ed8; }
.btn-secondary { background: var(--surface-alt); color: var(--ink); border-color: var(--border); }
.btn-secondary:hover:not(:disabled) { background: #e2e8f0; }
.btn-ghost { background: transparent; color: var(--ink); border-color: var(--border-soft); }
.btn-ghost:hover:not(:disabled) { background: var(--surface-alt); }
.btn-amber { background: #fef3c7; color: #92400e; border-color: #f59e0b; }
.btn-amber:hover { background: #fde68a; }
.btn-danger { background: #fee2e2; color: #991b1b; border-color: #ef4444; }
.btn-danger:hover { background: #fecaca; }
.btn-purple { background: #ede9fe; color: #5b21b6; border-color: #8b5cf6; }
.btn-purple:hover { background: #ddd6fe; }
.suite-header-row {
  display: flex;
  justify-content: space-between;
  align-items: flex-start;
  gap: 1rem;
  flex-wrap: wrap;
  margin-bottom: 1rem;
}
.suite-header h1 { margin: 0 0 0.3rem; font-size: 1.55rem; }
.table-wrap { overflow-x: auto; border: 1px solid var(--border-soft); border-radius: 8px; background: var(--surface); }
.matrix-table, .data-table, .dist-matrix {
  width: 100%;
  border-collapse: collapse;
  font-size: 0.86rem;
}
.matrix-table th, .matrix-table td, .data-table th, .data-table td, .dist-matrix th, .dist-matrix td {
  padding: 0.5rem 0.65rem;
  border-bottom: 1px solid var(--border-soft);
  text-align: left;
  vertical-align: middle;
}
.matrix-table thead th, .data-table thead th, .dist-matrix thead th {
  background: var(--surface-alt);
  font-weight: 700;
  color: var(--ink);
  white-space: nowrap;
}
.matrix-na { color: #94a3b8; font-size: 0.8rem; }
.matrix-none { color: #64748b; font-size: 0.82rem; }
.matrix-cell {
  width: 100%;
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 0.1rem;
  padding: 0.35rem 0.55rem;
  border-radius: 6px;
  border: 1px solid #bfdbfe;
  background: #eff6ff;
  color: var(--ink);
  cursor: pointer;
  font-family: var(--font-sans);
}
.matrix-cell:hover { background: #dbeafe; border-color: var(--k-blue); }
.matrix-cell.active { background: var(--k-blue); color: #fff; border-color: #1d4ed8; }
.matrix-cell.active .matrix-rho { color: #dbeafe; }
.matrix-cnt { font-weight: 700; font-size: 0.9rem; }
.matrix-rho { font-family: var(--font-mono); font-size: 0.74rem; color: var(--muted); }
.filter-bar {
  display: flex;
  flex-wrap: wrap;
  gap: 0.6rem;
  align-items: flex-end;
  background: var(--surface);
  border: 1px solid var(--border-soft);
  border-radius: 8px;
  padding: 0.8rem;
  margin-bottom: 0.85rem;
}
.filter-field {
  display: flex;
  flex-direction: column;
  gap: 0.22rem;
  font-size: 0.74rem;
  font-weight: 600;
  color: var(--muted);
}
.filter-search { flex: 1 1 220px; }
.filter-field input, .filter-field select, .speed-control select {
  font-family: var(--font-sans);
  font-size: 0.84rem;
  padding: 0.36rem 0.55rem;
  border: 1px solid var(--border);
  border-radius: 6px;
  background: #fff;
  color: var(--ink);
}
.data-table tbody tr:hover { background: #f8fafc; }
.row-non-anomaly { background: #fef2f2 !important; }
.trace-link { font-weight: 600; }
.table-sub { font-size: 0.8rem; color: var(--muted); margin-top: 0.2rem; }
.cell-actions { white-space: nowrap; }
.pill, .badge {
  display: inline-flex;
  align-items: center;
  font-family: var(--font-mono);
  font-size: 0.72rem;
  font-weight: 700;
  padding: 0.14rem 0.45rem;
  border-radius: 999px;
  white-space: nowrap;
}
.pill { background: var(--surface-alt); color: var(--ink); }
.pill-strict { background: #dcfce7; color: #166534; }
.pill-tie { background: #fef3c7; color: #92400e; }
.pill-cycle { background: #ede9fe; color: #5b21b6; }
.pill-growth { background: #e0f2fe; color: #075985; }
.pill-math { background: #f8fafc; border: 1px solid var(--border-soft); color: var(--ink); font-family: var(--font-sans); font-weight: 600; }
.badge-init { background: #e2e8f0; color: #334155; }
.badge-warn, .badge-diverge { background: #d97706; color: #fff; }
.badge-penalty { background: #dc2626; color: #fff; }
.badge-save { background: #16a34a; color: #fff; }
.badge-origin { background: #991b1b; color: #fff; }
.badge-cycle { background: #7c3aed; color: #fff; }
.badge-danger { background: #fee2e2; color: #991b1b; border: 1px solid #dc2626; }
.trace-page { display: flex; flex-direction: column; gap: 0.9rem; }
.trace-nav-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 0.75rem;
  flex-wrap: wrap;
}
.trace-nav-row .breadcrumbs { margin-bottom: 0; }
.trace-pager { display: flex; gap: 0.4rem; flex-wrap: wrap; }
.alert-non-anomaly {
  background: #fee2e2;
  border: 1.5px solid #dc2626;
  color: #7f1d1d;
  border-radius: 8px;
  padding: 0.75rem 1rem;
  font-size: 0.9rem;
}
.trace-title-row {
  display: flex;
  justify-content: space-between;
  align-items: flex-start;
  gap: 1rem;
  flex-wrap: wrap;
}
.trace-title { margin: 0 0 0.4rem; font-size: 1.35rem; line-height: 1.25; }
.trace-meta {
  display: flex;
  flex-wrap: wrap;
  gap: 0.35rem 0.9rem;
  font-size: 0.84rem;
  color: var(--muted);
}
.trace-kpis { display: flex; gap: 0.5rem; flex-wrap: wrap; }
.mini-kpi {
  background: var(--bg);
  border: 1px solid var(--border-soft);
  border-radius: 7px;
  padding: 0.38rem 0.65rem;
  display: flex;
  flex-direction: column;
  min-width: 78px;
}
.mini-lbl { font-size: 0.68rem; text-transform: uppercase; color: var(--muted); font-weight: 600; }
.mini-kpi strong { font-family: var(--font-mono); font-size: 0.95rem; }
.text-k { color: var(--k-blue); }
.text-k1 { color: var(--k1-red); }
.text-good { color: var(--green); }
.geom-strip {
  margin-top: 0.7rem;
  padding-top: 0.6rem;
  border-top: 1px solid var(--border-soft);
  font-size: 0.83rem;
  color: var(--muted);
}
.geom-details { margin-top: 0.65rem; padding-top: 0.55rem; border-top: 1px solid var(--border-soft); font-size: 0.84rem; }
.geom-details summary { cursor: pointer; color: var(--ink); margin-bottom: 0.5rem; }
.dist-matrix th, .dist-matrix td { padding: 0.28rem 0.5rem; font-family: var(--font-mono); font-size: 0.8rem; text-align: center; }
.legend-strip {
  margin-top: 0.6rem;
  padding-top: 0.55rem;
  border-top: 1px solid var(--border-soft);
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.5rem 0.75rem;
  font-size: 0.8rem;
  color: var(--muted);
}
.legend-item { display: inline-flex; align-items: center; gap: 0.3rem; }
.srv-chip {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  color: #fff;
  font-family: var(--font-mono);
  font-size: 0.72rem;
  font-weight: 700;
  padding: 0.08rem 0.38rem;
  border-radius: 4px;
}
.srv-extra { outline: 1.5px dashed #0f172a; outline-offset: 1px; }
.req-dot {
  width: 12px; height: 12px; border-radius: 50%;
  background: #fef3c7; border: 2px solid #d97706; display: inline-block;
}
.virt-dot {
  width: 10px; height: 10px; transform: rotate(45deg);
  background: #fff; border: 2px solid #2563eb; display: inline-block;
}
.controls-card { padding: 0.85rem 1.05rem; }
.controls-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 0.75rem;
  flex-wrap: wrap;
}
.btn-group, .milestone-group { display: flex; align-items: center; gap: 0.35rem; flex-wrap: wrap; }
.speed-control { display: inline-flex; align-items: center; gap: 0.35rem; font-size: 0.8rem; color: var(--muted); font-weight: 600; }
.step-readout { display: inline-flex; align-items: center; gap: 0.55rem; font-family: var(--font-mono); font-size: 0.9rem; }
.req-pill {
  background: #fef3c7;
  color: #92400e;
  border: 1px solid #f59e0b;
  border-radius: 999px;
  padding: 0.14rem 0.6rem;
  font-size: 0.8rem;
  font-weight: 700;
}
.scrubber-row {
  margin-top: 0.65rem;
  display: flex;
  align-items: center;
  gap: 0.9rem;
  flex-wrap: wrap;
}
#step-slider { flex: 1 1 280px; accent-color: var(--k-blue); cursor: pointer; }
.kbd-hint { font-size: 0.76rem; color: var(--muted); }
.stage-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 0.9rem;
}
@media (max-width: 860px) {
  .stage-grid { grid-template-columns: 1fr; }
}
.stage-card {
  background: var(--surface);
  border: 2px solid var(--border-soft);
  border-radius: var(--radius);
  padding: 0.8rem 0.9rem;
  box-shadow: var(--shadow);
  transition: border-color 0.15s ease, background 0.15s ease;
}
.stage-grid.state-origin .stage-card { border-color: #dc2626; background: #fffafa; }
.stage-grid.state-penalty .stage-card { border-color: #f87171; }
.stage-grid.state-diverge .stage-card { border-color: #f59e0b; }
.stage-grid.state-advantage .stage-card { border-color: #4ade80; }
.stage-card-head {
  display: flex;
  justify-content: space-between;
  align-items: baseline;
  gap: 0.5rem;
  margin-bottom: 0.45rem;
}
.stage-card-head h2 { margin: 0; font-size: 1rem; }
.stage-costs { display: flex; gap: 0.8rem; font-family: var(--font-mono); font-size: 0.84rem; color: var(--muted); }
.stage-svg { width: 100%; height: auto; display: block; }
.stage-detail {
  margin: 0.55rem 0 0;
  padding-top: 0.5rem;
  border-top: 1px solid var(--border-soft);
  font-family: var(--font-mono);
  font-size: 0.8rem;
  color: var(--muted);
  min-height: 2.3em;
}
.step-summary-card { padding: 0.85rem 1.05rem; }
.step-summary-top {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 0.75rem;
  flex-wrap: wrap;
}
.badge-row { display: flex; gap: 0.4rem; flex-wrap: wrap; }
.delta-readout { display: flex; gap: 1rem; font-family: var(--font-mono); font-size: 0.9rem; }
.step-summary-note { margin: 0.45rem 0 0; font-size: 0.92rem; color: var(--ink); }
.timeline-card { padding: 0.9rem 1.05rem; display: flex; flex-direction: column; gap: 0.7rem; }
.cost-chart-wrap { width: 100%; overflow-x: auto; }
.cost-chart-svg { width: 100%; min-width: 560px; height: auto; display: block; }
.chart-hit { cursor: pointer; }
.chart-hit:hover { fill: rgba(37, 99, 235, 0.08); }
.timeline-head { display: flex; justify-content: space-between; align-items: baseline; font-size: 0.84rem; font-weight: 600; }
.timeline-chips {
  display: flex;
  gap: 0.35rem;
  overflow-x: auto;
  padding-bottom: 0.25rem;
}
.t-chip {
  font-family: var(--font-mono);
  font-size: 0.76rem;
  font-weight: 600;
  padding: 0.26rem 0.52rem;
  border-radius: 6px;
  border: 1px solid var(--border);
  background: var(--bg);
  color: var(--ink);
  cursor: pointer;
  white-space: nowrap;
}
.t-chip:hover { border-color: var(--k-blue); background: #eff6ff; }
.t-chip.chip-diverge { border-color: #f59e0b; background: #fffbeb; }
.t-chip.chip-penalty { border-color: #f87171; background: #fef2f2; }
.t-chip.chip-origin { border-color: #991b1b; background: #fee2e2; color: #991b1b; }
.t-chip.chip-save { border-color: #4ade80; background: #f0fdf4; }
.t-chip.chip-cycle { box-shadow: inset 0 -2px 0 #7c3aed; }
.t-chip.active {
  background: var(--ink);
  color: #ffffff;
  border-color: var(--ink);
}
.rationale-card { border-left: 4px solid var(--k-blue); display: flex; flex-direction: column; gap: 0.85rem; }
.rationale-head {
  display: flex;
  justify-content: space-between;
  align-items: flex-start;
  gap: 0.75rem;
  flex-wrap: wrap;
}
.rationale-eyebrow { font-size: 0.74rem; text-transform: uppercase; letter-spacing: 0.05em; font-weight: 700; color: var(--k-blue); }
.rationale-head h2 { margin: 0.15rem 0 0; font-size: 1.18rem; }
.rationale-tags { display: flex; align-items: center; gap: 0.45rem; flex-wrap: wrap; }
.rationale-highlight {
  background: #eff6ff;
  border: 1px solid #bfdbfe;
  border-radius: 8px;
  padding: 0.85rem 1rem;
}
.rationale-highlight h3, .rationale-context h3 { margin: 0 0 0.35rem; font-size: 0.92rem; color: #1e3a8a; }
.rationale-highlight p { margin: 0; font-size: 0.92rem; }
.rationale-context {
  background: #f8fafc;
  border: 1px solid var(--border-soft);
  border-radius: 8px;
  padding: 0.8rem 1rem;
  font-size: 0.89rem;
}
.rationale-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(270px, 1fr));
  gap: 0.7rem;
  margin: 0;
}
.rationale-item {
  background: var(--bg);
  border: 1px solid var(--border-soft);
  border-radius: 8px;
  padding: 0.7rem 0.85rem;
}
.rationale-item dt { font-size: 0.76rem; font-weight: 700; text-transform: uppercase; color: var(--muted); margin-bottom: 0.25rem; }
.rationale-item dd { margin: 0; font-size: 0.88rem; }
/* Offline HTML/Unicode math formatting */
.math { font-family: Georgia, "Times New Roman", serif; font-style: italic; white-space: normal; }
.math-text { font-style: normal; font-family: var(--font-sans); font-size: 0.92em; }
.math-block {
  font-family: Georgia, "Times New Roman", serif;
  font-style: italic;
  text-align: center;
  padding: 0.65rem 0.9rem;
  margin: 0.55rem 0;
  background: var(--surface);
  border: 1px solid var(--border-soft);
  border-radius: 6px;
  overflow-x: auto;
}
.frac {
  display: inline-flex;
  flex-direction: column;
  align-items: center;
  vertical-align: middle;
  margin: 0 0.14em;
  font-size: 0.86em;
  line-height: 1.1;
}
.frac-num { border-bottom: 1px solid currentColor; padding: 0 0.18em 0.08em; }
.frac-den { padding: 0.08em 0.18em 0; }
/* Families document page */
.doc-card { display: flex; flex-direction: column; gap: 0.45rem; }
.doc-h1 { margin: 0 0 0.5rem; font-size: 1.6rem; }
.doc-h2 { margin: 1.25rem 0 0.4rem; font-size: 1.25rem; border-bottom: 1px solid var(--border-soft); padding-bottom: 0.3rem; }
.doc-h3 { margin: 1rem 0 0.3rem; font-size: 1.08rem; }
.doc-h4 { margin: 0.85rem 0 0.25rem; font-size: 0.98rem; display: flex; align-items: center; gap: 0.6rem; flex-wrap: wrap; }
.inline-trace-btn {
  font-size: 0.78rem;
  font-weight: 600;
  background: #eff6ff;
  border: 1px solid #bfdbfe;
  padding: 0.15rem 0.5rem;
  border-radius: 5px;
}
.doc-divider { border: 0; border-top: 1px solid var(--border-soft); margin: 1rem 0; }
.doc-p { margin: 0.25rem 0; font-size: 0.93rem; }
.doc-list { margin: 0.25rem 0 0.5rem; padding-left: 1.35rem; font-size: 0.91rem; }
.doc-list li { margin: 0.28rem 0; }
.site-footer { border-top: 1px solid var(--border-soft); background: var(--surface); margin-top: 2rem; }
.footer-inner { padding: 0.9rem 1.25rem; font-size: 0.82rem; color: var(--muted); }
/* SVG text styles shared with src/report/svg.rs (§6.4) */
svg .col-hdr { font: bold 12px monospace; fill: #1e293b; }
svg .v-lbl { font: bold 10px monospace; fill: #0f172a; }
svg .w-lbl { font: 9px monospace; fill: #475569; }
svg .srv-lbl { font: bold 9px monospace; fill: #ffffff; }
svg .virt-lbl { font: bold 8px monospace; fill: #0f172a; }
svg .anno { font: 9px monospace; fill: #334155; }
svg .cost-txt { font: 10px monospace; fill: #1e293b; }
svg .cost-bad { font: bold 11px monospace; fill: #b91c1c; }
svg .cost-good { font: bold 11px monospace; fill: #15803d; }
svg .badge-txt { font: bold 9px monospace; fill: #ffffff; }
"##;

const VIEWER_JS: &str = r##"(function () {
  "use strict";

  // --- 1. Interactive Trace Viewer ---
  var dataEl = document.getElementById("trace-data");
  if (dataEl) {
    initTraceViewer(JSON.parse(dataEl.textContent));
  }

  // --- 2. Suite Filter / Sort & Discovery Matrix ---
  var witnessTable = document.getElementById("witness-table");
  if (witnessTable) {
    initSuiteBrowser(witnessTable);
  }

  function initTraceViewer(trace) {
    var cur = 0;
    var timer = null;
    var maxStep = trace.steps.length - 1;

    var frameK = document.getElementById("frame-k");
    var frameK1 = document.getElementById("frame-k1");
    var stageGrid = document.getElementById("stage-grid");
    var kStepCost = document.getElementById("k-step-cost");
    var kCumCost = document.getElementById("k-cum-cost");
    var k1StepCost = document.getElementById("k1-step-cost");
    var k1CumCost = document.getElementById("k1-cum-cost");
    var detailK = document.getElementById("detail-k");
    var detailK1 = document.getElementById("detail-k1");
    var stepCounter = document.getElementById("step-counter");
    var stepReqBadge = document.getElementById("step-req-badge");
    var stepBadges = document.getElementById("step-badges");
    var stepDeltaEl = document.getElementById("step-delta");
    var cumDeltaEl = document.getElementById("cum-delta");
    var summaryNote = document.getElementById("step-summary-note");
    var slider = document.getElementById("step-slider");
    var btnFirst = document.getElementById("btn-first");
    var btnPrev = document.getElementById("btn-prev");
    var btnPlay = document.getElementById("btn-play");
    var btnNext = document.getElementById("btn-next");
    var btnLast = document.getElementById("btn-last");
    var speedSel = document.getElementById("play-speed");
    var cursorLine = document.getElementById("cost-cursor");
    var cursorDotK = document.getElementById("cost-dot-k");
    var cursorDotK1 = document.getElementById("cost-dot-k1");
    var chips = Array.prototype.slice.call(document.querySelectorAll("#timeline-chips .t-chip"));

    function setSignedClass(el, sign) {
      el.classList.remove("text-k1", "text-good");
      if (sign > 0) el.classList.add("text-k1");
      else if (sign < 0) el.classList.add("text-good");
    }

    function renderStep(idx) {
      cur = Math.max(0, Math.min(maxStep, idx));
      var st = trace.steps[cur];
      if (!st) return;

      frameK.innerHTML = st.svg_k;
      frameK1.innerHTML = st.svg_k1;
      stageGrid.className = "stage-grid state-" + st.border_state;

      kStepCost.textContent = "+" + st.step_cost_k;
      kCumCost.textContent = st.cum_cost_k;
      k1StepCost.textContent = "+" + st.step_cost_k1;
      k1CumCost.textContent = st.cum_cost_k1;
      detailK.textContent = st.detail_k;
      detailK1.textContent = st.detail_k1;

      stepCounter.textContent = "Step " + st.step + " / " + trace.total_steps;
      stepReqBadge.textContent = st.request_label;
      stepDeltaEl.textContent = st.step_delta;
      cumDeltaEl.textContent = st.cum_delta;
      setSignedClass(stepDeltaEl, st.step_delta_sign);
      setSignedClass(cumDeltaEl, st.cum_delta_sign);
      summaryNote.textContent = st.summary_note;

      stepBadges.innerHTML = "";
      for (var i = 0; i < st.badges.length; i++) {
        var b = document.createElement("span");
        b.className = "badge badge-" + st.badges[i].kind;
        b.textContent = st.badges[i].label;
        stepBadges.appendChild(b);
      }

      slider.value = String(cur);
      btnFirst.disabled = cur === 0;
      btnPrev.disabled = cur === 0;
      btnNext.disabled = cur === maxStep;
      btnLast.disabled = cur === maxStep;

      if (cursorLine) {
        cursorLine.setAttribute("x1", String(st.chart_x));
        cursorLine.setAttribute("x2", String(st.chart_x));
      }
      if (cursorDotK) {
        cursorDotK.setAttribute("cx", String(st.chart_x));
        cursorDotK.setAttribute("cy", String(st.chart_yk));
      }
      if (cursorDotK1) {
        cursorDotK1.setAttribute("cx", String(st.chart_x));
        cursorDotK1.setAttribute("cy", String(st.chart_yk1));
      }

      for (var j = 0; j < chips.length; j++) {
        var active = j === cur;
        chips[j].classList.toggle("active", active);
        if (active && typeof chips[j].scrollIntoView === "function") {
          chips[j].scrollIntoView({ behavior: "smooth", inline: "nearest", block: "nearest" });
        }
      }
    }

    function stopPlay() {
      if (timer !== null) {
        clearInterval(timer);
        timer = null;
      }
      btnPlay.textContent = "▶ Play";
    }

    function startPlay() {
      if (cur >= maxStep) renderStep(0);
      stopPlay();
      btnPlay.textContent = "⏸ Pause";
      var ms = parseInt(speedSel.value, 10) || 800;
      timer = setInterval(function () {
        if (cur >= maxStep) {
          stopPlay();
        } else {
          renderStep(cur + 1);
        }
      }, ms);
    }

    btnFirst.addEventListener("click", function () { stopPlay(); renderStep(0); });
    btnPrev.addEventListener("click", function () { stopPlay(); renderStep(cur - 1); });
    btnNext.addEventListener("click", function () { stopPlay(); renderStep(cur + 1); });
    btnLast.addEventListener("click", function () { stopPlay(); renderStep(maxStep); });
    btnPlay.addEventListener("click", function () {
      if (timer !== null) stopPlay();
      else startPlay();
    });
    speedSel.addEventListener("change", function () {
      if (timer !== null) startPlay();
    });
    slider.addEventListener("input", function () {
      stopPlay();
      renderStep(parseInt(slider.value, 10) || 0);
    });

    // Timeline chips
    chips.forEach(function (chip) {
      chip.addEventListener("click", function () {
        stopPlay();
        renderStep(parseInt(chip.getAttribute("data-step"), 10) || 0);
      });
    });

    // Milestone buttons
    document.querySelectorAll("[data-jump-step]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        stopPlay();
        renderStep(parseInt(btn.getAttribute("data-jump-step"), 10) || 0);
      });
    });

    // Clickable cumulative cost chart hit targets
    document.querySelectorAll(".chart-hit").forEach(function (rect) {
      rect.addEventListener("click", function () {
        stopPlay();
        renderStep(parseInt(rect.getAttribute("data-step"), 10) || 0);
      });
    });

    // Keyboard shortcuts
    document.addEventListener("keydown", function (ev) {
      var tag = (ev.target && ev.target.tagName) ? ev.target.tagName.toLowerCase() : "";
      if (tag === "input" || tag === "select" || tag === "textarea") return;
      if (ev.key === "ArrowRight") { ev.preventDefault(); stopPlay(); renderStep(cur + 1); }
      else if (ev.key === "ArrowLeft") { ev.preventDefault(); stopPlay(); renderStep(cur - 1); }
      else if (ev.key === "Home") { ev.preventDefault(); stopPlay(); renderStep(0); }
      else if (ev.key === "End") { ev.preventDefault(); stopPlay(); renderStep(maxStep); }
      else if (ev.key === " ") {
        ev.preventDefault();
        if (timer !== null) stopPlay(); else startPlay();
      } else if ((ev.key === "d" || ev.key === "D") && trace.first_diverge !== null) {
        stopPlay(); renderStep(trace.first_diverge);
      } else if ((ev.key === "a" || ev.key === "A") && trace.anomaly_origin !== null) {
        stopPlay(); renderStep(trace.anomaly_origin);
      }
    });

    // Support optional hash `#t=5` to deep-link directly to a specific step.
    var initStep = 0;
    if (window.location.hash && /^#t=\d+$/.test(window.location.hash)) {
      initStep = parseInt(window.location.hash.slice(3), 10) || 0;
    }
    renderStep(initStep);
  }

  function initSuiteBrowser(table) {
    var tbody = table.querySelector("tbody");
    var rows = Array.prototype.slice.call(tbody.querySelectorAll("tr"));
    var searchEl = document.getElementById("filter-search");
    var algoEl = document.getElementById("filter-algo");
    var metricEl = document.getElementById("filter-metric");
    var initEl = document.getElementById("filter-init");
    var tagEl = document.getElementById("filter-tag");
    var cycleEl = document.getElementById("filter-cycle");
    var growthEl = document.getElementById("filter-growth");
    var sortEl = document.getElementById("sort-by");
    var resetBtn = document.getElementById("filter-reset");
    var countEl = document.getElementById("filter-count");
    var matrixBtns = Array.prototype.slice.call(document.querySelectorAll(".matrix-cell"));

    function syncMatrixHighlight() {
      var a = algoEl.value;
      var m = metricEl.value;
      matrixBtns.forEach(function (btn) {
        var match = a && m && btn.getAttribute("data-matrix-algo") === a && btn.getAttribute("data-matrix-metric") === m;
        btn.classList.toggle("active", Boolean(match));
      });
    }

    function applyFilterAndSort() {
      var q = (searchEl.value || "").trim().toLowerCase();
      var a = algoEl.value;
      var m = metricEl.value;
      var im = initEl.value;
      var tg = tagEl.value;
      var cyc = cycleEl.value;
      var gr = growthEl ? growthEl.value : "";

      var visible = 0;
      rows.forEach(function (row) {
        var ok = true;
        if (q && row.getAttribute("data-search").indexOf(q) === -1) ok = false;
        if (a && row.getAttribute("data-algo") !== a) ok = false;
        if (m && row.getAttribute("data-metric") !== m) ok = false;
        if (im && row.getAttribute("data-init") !== im) ok = false;
        if (tg && row.getAttribute("data-tag") !== tg) ok = false;
        if (cyc && row.getAttribute("data-cycle") !== cyc) ok = false;
        if (gr && row.getAttribute("data-growth") !== gr) ok = false;
        row.style.display = ok ? "" : "none";
        if (ok) visible++;
      });

      var mode = sortEl.value;
      var sorted = rows.slice().sort(function (r1, r2) {
        function num(r, attr) { return parseInt(r.getAttribute(attr), 10) || 0; }
        if (mode === "ratio-desc") return num(r2, "data-ratio-rank") - num(r1, "data-ratio-rank");
        if (mode === "delta-desc") return num(r2, "data-delta-rank") - num(r1, "data-delta-rank");
        if (mode === "len-asc") return num(r1, "data-len") - num(r2, "data-len");
        if (mode === "len-desc") return num(r2, "data-len") - num(r1, "data-len");
        if (mode === "k-asc") return num(r1, "data-k") - num(r2, "data-k");
        return num(r1, "data-idx") - num(r2, "data-idx");
      });
      sorted.forEach(function (row) { tbody.appendChild(row); });

      if (countEl) {
        countEl.textContent = "Showing " + visible + " of " + rows.length + " traces";
      }
      syncMatrixHighlight();
    }

    [searchEl, algoEl, metricEl, initEl, tagEl, cycleEl, sortEl].forEach(function (el) {
      if (!el) return;
      el.addEventListener("input", applyFilterAndSort);
      el.addEventListener("change", applyFilterAndSort);
    });
    if (growthEl) growthEl.addEventListener("change", applyFilterAndSort);

    matrixBtns.forEach(function (btn) {
      btn.addEventListener("click", function () {
        var ba = btn.getAttribute("data-matrix-algo");
        var bm = btn.getAttribute("data-matrix-metric");
        if (algoEl.value === ba && metricEl.value === bm) {
          algoEl.value = "";
          metricEl.value = "";
        } else {
          algoEl.value = ba;
          metricEl.value = bm;
        }
        applyFilterAndSort();
      });
    });

    if (resetBtn) {
      resetBtn.addEventListener("click", function () {
        searchEl.value = "";
        algoEl.value = "";
        metricEl.value = "";
        initEl.value = "";
        tagEl.value = "";
        cycleEl.value = "";
        if (growthEl) growthEl.value = "";
        sortEl.value = "default";
        applyFilterAndSort();
      });
    }
  }
})();
"##;
