//! Self-contained, pure-integer SVG step-by-step metric-embedded algorithm-trace visualizer.
//!
//! Implements PLAN.md §6.4:
//! - Deterministically replays each canonical `Witness` via [`crate::report::trace::replay_visual_trace`]
//!   to recover exact server movements, algorithm-specific internal state, and anomaly-origin /
//!   cycle markers.
//! - Renders a header banner + legend, a cumulative cost progression strip (`cum_k` vs `cum_{k+1}`),
//!   and a step-by-step table (`t = 0..=|sigma|`) placing `k`-server and `(k+1)`-server
//!   configurations side-by-side directly on the metric space (`Line`, `Tree`, `General`, `Uniform`).
//! - Uses exclusively exact integer / rational arithmetic (`i64`, `Ratio<i64>`, `BigRational`) —
//!   zero floating-point arithmetic.

use std::collections::VecDeque;
use std::fmt::Write;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{Signed, ToPrimitive, Zero};

use crate::algo::{AlgorithmKind, format_big_rational};
use crate::metric::{Distance, Metric, MetricSpace, Rational, TreeMetric, TreePoint, VertexId};
use crate::report::trace::{
    AlgoStepAnnotation, DetSnapshot, HarmonicSnapshot, PagingAction, SnapshotState, StepRow,
    VisualTrace, replay_visual_trace,
};
use crate::search::{TieBreakTag, Witness};

pub const SERVER_COLORS: &[&str] = &[
    "#2563eb", // s0: blue
    "#dc2626", // s1: red
    "#16a34a", // s2: green
    "#d97706", // s3: amber
    "#9333ea", // s4: purple
    "#0891b2", // s5: cyan
    "#db2777", // s6: pink
];

// Pure-integer layout geometry constants (pixels).
const MARGIN_X: i64 = 16;
const STEP_COL_W: i64 = 132;
const CELL_W: i64 = 410;
/// Public width of a single metric snapshot cell (`viewBox` width) for interactive HTML reuse.
pub const SNAPSHOT_CELL_W: i64 = CELL_W;
const COST_COL_W: i64 = 196;
const COL_GAP: i64 = 8;
const TOTAL_W: i64 = MARGIN_X * 2 + STEP_COL_W + CELL_W * 2 + COST_COL_W + COL_GAP * 3;
const ROW_GAP: i64 = 8;

/// Pre-rendered pure-integer SVG assets for an interactive step-by-step HTML trace viewer.
#[derive(Debug, Clone)]
pub struct InteractiveSvgBundle {
    /// Width of each individual metric snapshot (`viewBox` width).
    pub cell_w: i64,
    /// Height of each individual metric snapshot (`viewBox` height).
    pub cell_h: i64,
    /// Shared `<defs>` block declaring server arrowhead markers (`arr-0..`, `arr-virt`).
    pub defs_svg: String,
    /// Per-step inner SVG markup for the `k`-server side (`0..=|sigma|`, origin `(0, 0)`).
    pub step_svgs_k: Vec<String>,
    /// Per-step inner SVG markup for the `(k+1)`-server side (`0..=|sigma|`, origin `(0, 0)`).
    pub step_svgs_k1: Vec<String>,
    /// Standalone interactive cumulative cost progression `<svg>` with clickable step targets.
    pub cost_chart_svg: String,
    /// Exact integer `(x, y_k, y_k1)` chart coordinates for each step `t = 0..=|sigma|`.
    pub cost_chart_points: Vec<(i64, i64, i64)>,
}

/// Renders reusable per-step SVG snapshot frames and an interactive cumulative cost chart
/// from a verified `VisualTrace` using the exact same pure-integer geometry as §6.4.
pub fn render_interactive_svg_bundle(
    witness: &Witness,
    trace: &VisualTrace,
) -> InteractiveSvgBundle {
    let layout = MetricLayout::compute(&trace.metric, trace.algorithm);
    let defs_svg = render_marker_defs();

    let mut step_svgs_k = Vec::with_capacity(trace.rows.len());
    let mut step_svgs_k1 = Vec::with_capacity(trace.rows.len());

    for row in &trace.rows {
        let (stroke, stroke_w) = row_border_style(row);
        let mut sk = String::with_capacity(2048);
        draw_metric_snapshot(
            &mut sk,
            witness,
            trace,
            &layout,
            &row.side_k,
            row.request,
            false,
            0,
            0,
            stroke,
            stroke_w,
        );
        step_svgs_k.push(sk);

        let mut sk1 = String::with_capacity(2048);
        draw_metric_snapshot(
            &mut sk1,
            witness,
            trace,
            &layout,
            &row.side_k1,
            row.request,
            true,
            0,
            0,
            stroke,
            stroke_w,
        );
        step_svgs_k1.push(sk1);
    }

    let (cost_chart_svg, cost_chart_points) = render_interactive_cost_chart(witness, trace);

    InteractiveSvgBundle {
        cell_w: CELL_W,
        cell_h: layout.cell_h,
        defs_svg,
        step_svgs_k,
        step_svgs_k1,
        cost_chart_svg,
        cost_chart_points,
    }
}

fn render_marker_defs() -> String {
    let mut defs = String::with_capacity(1024);
    let _ = writeln!(defs, "<defs>");
    for (idx, color) in SERVER_COLORS.iter().enumerate() {
        let _ = writeln!(
            defs,
            r##"  <marker id="arr-{idx}" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse"><path d="M 0 1 L 10 5 L 0 9 z" fill="{color}"/></marker>"##
        );
    }
    let _ = writeln!(
        defs,
        r##"  <marker id="arr-virt" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="5" markerHeight="5" orient="auto-start-reverse"><path d="M 0 1 L 10 5 L 0 9 z" fill="#64748b"/></marker>"##
    );
    let _ = writeln!(defs, "</defs>");
    defs
}

fn row_border_style(row: &StepRow) -> (&'static str, &'static str) {
    if row.is_anomaly_origin {
        ("#dc2626", "2")
    } else if row.is_penalty {
        ("#f87171", "1.4")
    } else if row.is_first_diverge {
        ("#f59e0b", "1.4")
    } else {
        ("#cbd5e1", "1")
    }
}

fn render_interactive_cost_chart(
    witness: &Witness,
    trace: &VisualTrace,
) -> (String, Vec<(i64, i64, i64)>) {
    const W: i64 = 960;
    const H: i64 = 152;
    const PLOT_X: i64 = 64;
    const PLOT_Y: i64 = 24;
    const PLOT_W: i64 = 754;
    const PLOT_H: i64 = 96;

    let steps = witness.sequence.len();
    let mut max_cost = BigRational::zero();
    for row in &trace.rows {
        if row.side_k.cum_cost() > &max_cost {
            max_cost = row.side_k.cum_cost().clone();
        }
        if row.side_k1.cum_cost() > &max_cost {
            max_cost = row.side_k1.cum_cost().clone();
        }
    }
    if max_cost.is_zero() {
        max_cost = BigRational::from_integer(BigInt::from(1));
    }

    let x_for = |t: usize| -> i64 {
        if steps == 0 {
            PLOT_X
        } else {
            PLOT_X + (t as i64 * PLOT_W) / (steps as i64)
        }
    };
    let y_for = |val: &BigRational| -> i64 {
        PLOT_Y + PLOT_H - big_rational_scale_i64(val, &max_cost, PLOT_H - 8) - 4
    };

    let mut points = Vec::with_capacity(trace.rows.len());
    for row in &trace.rows {
        points.push((
            x_for(row.step),
            y_for(row.side_k.cum_cost()),
            y_for(row.side_k1.cum_cost()),
        ));
    }

    let mut svg = String::with_capacity(4096);
    let _ = writeln!(
        svg,
        r##"<svg id="cost-chart-svg" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" class="cost-chart-svg" role="img" aria-label="Cumulative cost progression chart">"##
    );
    let _ = writeln!(
        svg,
        r##"  <rect x="0" y="0" width="{W}" height="{H}" rx="8" fill="#ffffff" stroke="#e2e8f0" stroke-width="1"/>"##
    );
    let _ = writeln!(
        svg,
        r##"  <text x="14" y="17" class="col-hdr">Cumulative Cost Progression: k={} (blue) vs k+1={} (red) — click any step to jump</text>"##,
        witness.k,
        witness.k + 1
    );
    let _ = writeln!(
        svg,
        r##"  <rect x="{PLOT_X}" y="{PLOT_Y}" width="{PLOT_W}" height="{PLOT_H}" fill="#f8fafc" stroke="#e2e8f0" stroke-width="1"/>"##
    );

    // Optional in-sequence positive-Delta cycle highlight band.
    if let Some((cs, ce)) = trace.in_seq_cycle {
        let x1 = x_for(cs);
        let x2 = x_for(ce);
        let _ = writeln!(
            svg,
            r##"  <rect x="{x1}" y="{PLOT_Y}" width="{}" height="{PLOT_H}" fill="#ede9fe" fill-opacity="0.55"/>"##,
            (x2 - x1).max(2)
        );
    }

    // Shade intervals where cum_{k+1}(t) > cum_k(t).
    for pair in trace.rows.windows(2) {
        let a = &pair[0];
        let b = &pair[1];
        if a.cum_delta.is_positive() || b.cum_delta.is_positive() {
            let (x1, y1_k, y1_k1) = points[a.step];
            let (x2, y2_k, y2_k1) = points[b.step];
            let _ = writeln!(
                svg,
                r##"  <polygon points="{x1},{y1_k1} {x2},{y2_k1} {x2},{y2_k} {x1},{y1_k}" fill="#fecaca" fill-opacity="0.58"/>"##
            );
        }
    }

    // Vertical grid & thinned tick labels for readability on long sequences.
    let label_stride = if steps <= 18 {
        1
    } else if steps <= 36 {
        2
    } else if steps <= 75 {
        5
    } else {
        10
    };
    for t in 0..=steps {
        let xt = x_for(t);
        let is_major = t == 0 || t == steps || t % label_stride == 0;
        let stroke = if is_major { "#e2e8f0" } else { "#f1f5f9" };
        let _ = writeln!(
            svg,
            r##"  <line x1="{xt}" y1="{PLOT_Y}" x2="{xt}" y2="{}" stroke="{stroke}" stroke-width="1"/>"##,
            PLOT_Y + PLOT_H
        );
        if is_major && (t == steps || steps.saturating_sub(t) >= label_stride.div_ceil(2) || t == 0)
        {
            let _ = writeln!(
                svg,
                r##"  <text x="{xt}" y="{}" text-anchor="middle" class="w-lbl">t={t}</text>"##,
                PLOT_Y + PLOT_H + 14
            );
        }
    }

    // Y-axis endpoints and midpoint.
    let _ = writeln!(
        svg,
        r##"  <text x="{}" y="{}" text-anchor="end" class="w-lbl">0</text>"##,
        PLOT_X - 6,
        PLOT_Y + PLOT_H
    );
    let _ = writeln!(
        svg,
        r##"  <text x="{}" y="{}" text-anchor="end" class="w-lbl">{}</text>"##,
        PLOT_X - 6,
        PLOT_Y + 9,
        escape_xml(&compact_rational(&max_cost))
    );

    // Anomaly origin marker.
    if let Some(origin_t) = trace.anomaly_origin_step {
        let xo = x_for(origin_t);
        let _ = writeln!(
            svg,
            r##"  <line x1="{xo}" y1="{PLOT_Y}" x2="{xo}" y2="{}" stroke="#991b1b" stroke-width="1.5" stroke-dasharray="4,2"/>"##,
            PLOT_Y + PLOT_H
        );
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="{}" class="cost-bad">t={origin_t} (Δ&gt;0)</text>"##,
            (xo + 4).min(PLOT_X + PLOT_W - 88),
            PLOT_Y + 13
        );
    }

    // Polylines and data dots.
    let mut pts_k = String::new();
    let mut pts_k1 = String::new();
    for (idx, &(xt, yk, yk1)) in points.iter().enumerate() {
        if idx > 0 {
            pts_k.push(' ');
            pts_k1.push(' ');
        }
        let _ = write!(pts_k, "{xt},{yk}");
        let _ = write!(pts_k1, "{xt},{yk1}");
    }
    let _ = writeln!(
        svg,
        r##"  <polyline fill="none" stroke="#2563eb" stroke-width="2.4" points="{pts_k}"/>"##
    );
    let _ = writeln!(
        svg,
        r##"  <polyline fill="none" stroke="#dc2626" stroke-width="2.4" points="{pts_k1}"/>"##
    );
    let dot_r = if steps > 40 { "2" } else { "2.8" };
    for &(xt, yk, yk1) in &points {
        let _ = writeln!(
            svg,
            r##"  <circle cx="{xt}" cy="{yk}" r="{dot_r}" fill="#2563eb"/>"##
        );
        let _ = writeln!(
            svg,
            r##"  <circle cx="{xt}" cy="{yk1}" r="{dot_r}" fill="#dc2626"/>"##
        );
    }

    // Active step cursor & highlighted markers (updated live by viewer.js).
    let (init_x, init_yk, init_yk1) = points.first().copied().unwrap_or((PLOT_X, PLOT_Y, PLOT_Y));
    let _ = writeln!(
        svg,
        r##"  <line id="cost-cursor" x1="{init_x}" y1="{PLOT_Y}" x2="{init_x}" y2="{}" stroke="#0f172a" stroke-width="2" stroke-dasharray="3,2"/>"##,
        PLOT_Y + PLOT_H
    );
    let _ = writeln!(
        svg,
        r##"  <circle id="cost-dot-k" cx="{init_x}" cy="{init_yk}" r="5" fill="#2563eb" stroke="#ffffff" stroke-width="1.8"/>"##
    );
    let _ = writeln!(
        svg,
        r##"  <circle id="cost-dot-k1" cx="{init_x}" cy="{init_yk1}" r="5" fill="#dc2626" stroke="#ffffff" stroke-width="1.8"/>"##
    );

    // Clickable step hit-zones for scrubbing.
    for (t, row) in trace.rows.iter().enumerate().take(steps + 1) {
        let xt = x_for(t);
        let left = if t == 0 {
            PLOT_X
        } else {
            (x_for(t - 1) + xt) / 2
        };
        let right = if t == steps {
            PLOT_X + PLOT_W
        } else {
            (xt + x_for(t + 1)) / 2
        };
        let hw = (right - left).max(4);
        let tip = format!(
            "t={t} | k={} | k+1={} | Δ={}",
            compact_rational(row.side_k.cum_cost()),
            compact_rational(row.side_k1.cum_cost()),
            signed_rational(&row.cum_delta)
        );
        let _ = writeln!(
            svg,
            r##"  <rect class="chart-hit" data-step="{t}" x="{left}" y="{PLOT_Y}" width="{hw}" height="{PLOT_H}" fill="transparent"><title>{}</title></rect>"##,
            escape_xml(&tip)
        );
    }

    // Right-side summary callout (final totals).
    if let Some(last) = trace.rows.last() {
        let rx = PLOT_X + PLOT_W + 14;
        let _ = writeln!(
            svg,
            r##"  <text x="{rx}" y="{}" class="cost-txt" fill="#2563eb">Final k:   {}</text>"##,
            PLOT_Y + 24,
            escape_xml(&compact_rational(last.side_k.cum_cost()))
        );
        let _ = writeln!(
            svg,
            r##"  <text x="{rx}" y="{}" class="cost-bad">Final k+1: {}</text>"##,
            PLOT_Y + 44,
            escape_xml(&compact_rational(last.side_k1.cum_cost()))
        );
        let delta_cls = if last.cum_delta.is_positive() {
            "cost-bad"
        } else {
            "cost-good"
        };
        let _ = writeln!(
            svg,
            r##"  <text x="{rx}" y="{}" class="{delta_cls}">Final Δ:   {}</text>"##,
            PLOT_Y + 64,
            escape_xml(&signed_rational(&last.cum_delta))
        );
        let _ = writeln!(
            svg,
            r##"  <text x="{rx}" y="{}" class="w-lbl">Ratio ρ:   {}</text>"##,
            PLOT_Y + 84,
            escape_xml(&witness.metrics.ratio)
        );
    }

    let _ = writeln!(svg, "</svg>");
    (svg, points)
}

/// Renders a standalone metric-embedded SVG algorithm-trace visualization for `witness`.
///
/// Replays `witness` deterministically to capture algorithm state and anomaly-origin markers.
/// Falls back to an error-annotated SVG only if `witness` itself is structurally invalid.
pub fn render_trajectory_svg(witness: &Witness) -> String {
    match render_trajectory_svg_checked(witness) {
        Ok(svg) => svg,
        Err(err) => render_error_svg(witness, &err),
    }
}

/// Renders the SVG trace and returns `Err` if witness replay or metric reconstruction fails.
pub fn render_trajectory_svg_checked(witness: &Witness) -> Result<String, String> {
    let (svg, _is_anomaly) = render_trajectory_svg_verified(witness)?;
    Ok(svg)
}

/// Renders the SVG trace and returns `(svg, is_anomaly)` where `is_anomaly` is `true` iff
/// exact replay confirms `cost_{k+1} > cost_k` (PLAN.md §6.5).
pub fn render_trajectory_svg_verified(witness: &Witness) -> Result<(String, bool), String> {
    let trace = replay_visual_trace(witness)?;
    let svg = render_visual_trace_svg(witness, &trace);
    Ok((svg, trace.is_anomaly))
}

fn render_error_svg(witness: &Witness, err: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="720" height="120" viewBox="0 0 720 120">
  <rect width="720" height="120" fill="#fef2f2" stroke="#dc2626"/>
  <text x="16" y="42" font-family="monospace" font-size="14" font-weight="bold" fill="#991b1b">Failed to render trace for {}</text>
  <text x="16" y="72" font-family="monospace" font-size="12" fill="#7f1d1d">{}</text>
</svg>
"##,
        escape_xml(&witness.id),
        escape_xml(err)
    )
}

/// Exact integer `(cos(theta) * 1000, sin(theta) * 1000)` lookup table for regular polygons
/// starting at the top (`-90 deg`, i.e. `(0, -1000)`) and advancing clockwise.
fn circle_unit_1000(count: usize, idx: usize) -> (i64, i64) {
    const C1: &[(i64, i64)] = &[(0, 0)];
    const C2: &[(i64, i64)] = &[(-1000, 0), (1000, 0)];
    const C3: &[(i64, i64)] = &[(0, -1000), (866, 500), (-866, 500)];
    const C4: &[(i64, i64)] = &[(-707, -707), (707, -707), (707, 707), (-707, 707)];
    const C5: &[(i64, i64)] = &[
        (0, -1000),
        (951, -309),
        (588, 809),
        (-588, 809),
        (-951, -309),
    ];
    const C6: &[(i64, i64)] = &[
        (0, -1000),
        (866, -500),
        (866, 500),
        (0, 1000),
        (-866, 500),
        (-866, -500),
    ];
    const C7: &[(i64, i64)] = &[
        (0, -1000),
        (782, -623),
        (975, 223),
        (434, 901),
        (-434, 901),
        (-975, 223),
        (-782, -623),
    ];
    const C8: &[(i64, i64)] = &[
        (0, -1000),
        (707, -707),
        (1000, 0),
        (707, 707),
        (0, 1000),
        (-707, 707),
        (-1000, 0),
        (-707, -707),
    ];
    const C9: &[(i64, i64)] = &[
        (0, -1000),
        (643, -766),
        (985, -174),
        (866, 500),
        (342, 940),
        (-342, 940),
        (-866, 500),
        (-985, -174),
        (-643, -766),
    ];
    const C10: &[(i64, i64)] = &[
        (0, -1000),
        (588, -809),
        (951, -309),
        (951, 309),
        (588, 809),
        (0, 1000),
        (-588, 809),
        (-951, 309),
        (-951, -309),
        (-588, -809),
    ];

    let tbl = match count {
        1 => C1,
        2 => C2,
        3 => C3,
        4 => C4,
        5 => C5,
        6 => C6,
        7 => C7,
        8 => C8,
        9 => C9,
        10 => C10,
        _ => {
            // Deterministic square-perimeter fallback for large n > 10 without floats.
            let perim = 4000i64;
            let pos = (idx as i64 * perim) / (count.max(1) as i64);
            return if pos < 1000 {
                (-1000 + 2 * pos, -1000)
            } else if pos < 2000 {
                (1000, -1000 + 2 * (pos - 1000))
            } else if pos < 3000 {
                (1000 - 2 * (pos - 2000), 1000)
            } else {
                (-1000, 1000 - 2 * (pos - 3000))
            };
        }
    };
    tbl[idx % tbl.len()]
}

/// Fixed per-witness vertex layout inside a snapshot cell (`0..CELL_W` x `0..metric_h`).
struct MetricLayout {
    /// Relative `(x, y)` coordinates of each vertex `0..n` inside a snapshot cell.
    coords: Vec<(i64, i64)>,
    /// Total height of a snapshot cell (including footer annotation bar).
    cell_h: i64,
    /// Height reserved for the metric drawing area above the footer annotation bar.
    metric_h: i64,
    /// Edges to draw: `(u, v, weight, is_essential)`.
    edges: Vec<(VertexId, VertexId, Distance, bool)>,
    /// Center `(cx, cy)` of the metric drawing area (used to offset edge labels outward).
    center: (i64, i64),
    /// Whether this layout is horizontal 1D (line or path tree).
    is_horizontal: bool,
}

impl MetricLayout {
    fn compute(metric: &MetricSpace, algorithm: AlgorithmKind) -> Self {
        let is_paging = matches!(algorithm, AlgorithmKind::Fifo | AlgorithmKind::Lru);
        let is_harmonic = algorithm == AlgorithmKind::Harmonic;
        match metric {
            MetricSpace::Line(line) => {
                let n = line.num_vertices();
                let cell_h = if algorithm == AlgorithmKind::LazyDc {
                    168
                } else if is_harmonic {
                    162
                } else {
                    146
                };
                let metric_h = cell_h - 32;
                let axis_y = if algorithm == AlgorithmKind::LazyDc {
                    68
                } else {
                    66
                };
                let xs = compute_line_xs(line.coordinates(), 42, CELL_W - 42);
                let coords: Vec<(i64, i64)> = xs.into_iter().map(|x| (x, axis_y)).collect();
                let edges: Vec<(VertexId, VertexId, Distance, bool)> = (0..n.saturating_sub(1))
                    .map(|i| (i, i + 1, line.dist(i, i + 1), true))
                    .collect();
                Self {
                    coords,
                    cell_h,
                    metric_h,
                    edges,
                    center: (CELL_W / 2, axis_y),
                    is_horizontal: true,
                }
            }
            MetricSpace::Tree(tree) => {
                let cell_h = if is_harmonic { 208 } else { 196 };
                let metric_h = cell_h - 32;
                let (coords, is_horizontal) = compute_tree_layout(tree, CELL_W, metric_h);
                let edges = tree
                    .edges()
                    .iter()
                    .map(|&(u, v, w)| (u, v, w, true))
                    .collect();
                Self {
                    coords,
                    cell_h,
                    metric_h,
                    edges,
                    center: (CELL_W / 2, metric_h / 2),
                    is_horizontal,
                }
            }
            MetricSpace::General(gen_m) => {
                let n = gen_m.num_vertices();
                let cell_h = if is_harmonic { 208 } else { 196 };
                let metric_h = cell_h - 32;
                let cx = CELL_W / 2;
                let cy = metric_h / 2 + 4;
                let radius = 56i64;
                let coords: Vec<(i64, i64)> = (0..n)
                    .map(|i| {
                        let (dx, dy) = circle_unit_1000(n, i);
                        (cx + (radius * dx) / 1000, cy + (radius * dy) / 1000)
                    })
                    .collect();
                let mut edges = Vec::new();
                for u in 0..n {
                    for v in (u + 1)..n {
                        let d_uv = gen_m.dist(u, v);
                        let is_essential = !(0..n).any(|w| {
                            w != u && w != v && gen_m.dist(u, w) + gen_m.dist(w, v) == d_uv
                        });
                        if is_essential || n <= 5 {
                            edges.push((u, v, d_uv, is_essential));
                        }
                    }
                }
                Self {
                    coords,
                    cell_h,
                    metric_h,
                    edges,
                    center: (cx, cy),
                    is_horizontal: false,
                }
            }
            MetricSpace::Uniform(u) => {
                let n = u.num_vertices();
                let cell_h = if is_paging {
                    206
                } else if is_harmonic {
                    200
                } else {
                    188
                };
                let metric_h = if is_paging { cell_h - 52 } else { cell_h - 32 };
                let cx = CELL_W / 2;
                let cy = metric_h / 2 + 4;
                let radius = if is_paging { 46 } else { 52 };
                let coords: Vec<(i64, i64)> = (0..n)
                    .map(|i| {
                        let (dx, dy) = circle_unit_1000(n, i);
                        (cx + (radius * dx) / 1000, cy + (radius * dy) / 1000)
                    })
                    .collect();
                // Draw outer ring + light clique chords for small n so K_n symmetry is clear.
                let mut edges = Vec::new();
                for a in 0..n {
                    for b in (a + 1)..n {
                        edges.push((a, b, 1, false));
                    }
                }
                Self {
                    coords,
                    cell_h,
                    metric_h,
                    edges,
                    center: (cx, cy),
                    is_horizontal: false,
                }
            }
        }
    }

    /// Maps an exact rational 1D line coordinate to a relative x pixel via piecewise-linear
    /// interpolation between bracketing vertices (exact even under minimum-gap clamping).
    fn line_rational_x(&self, line_coords: &[Distance], r: Rational) -> i64 {
        let n = line_coords.len();
        if n == 0 {
            return CELL_W / 2;
        }
        if n == 1 {
            return self.coords[0].0;
        }
        let first = Rational::from_integer(line_coords[0]);
        if r <= first {
            return self.coords[0].0;
        }
        let last = Rational::from_integer(line_coords[n - 1]);
        if r >= last {
            return self.coords[n - 1].0;
        }
        for i in 0..(n - 1) {
            let a = Rational::from_integer(line_coords[i]);
            let b = Rational::from_integer(line_coords[i + 1]);
            if r >= a && r <= b {
                let frac = (r - a) / (b - a);
                let dx = self.coords[i + 1].0 - self.coords[i].0;
                return self.coords[i].0 + rational_mul_round_i64(frac, dx);
            }
        }
        self.coords[n - 1].0
    }

    /// Maps an exact continuous `TreePoint` to a relative `(x, y)` pixel coordinate.
    fn tree_point_xy(&self, tree: &TreeMetric, p: TreePoint) -> (i64, i64) {
        match p {
            TreePoint::Vertex(v) => self.coords[v],
            TreePoint::Edge { edge_id, offset } => {
                let (u, v, w) = tree.edges()[edge_id];
                let (x1, y1) = self.coords[u];
                let (x2, y2) = self.coords[v];
                let frac = offset / Rational::from_integer(w);
                (
                    x1 + rational_mul_round_i64(frac, x2 - x1),
                    y1 + rational_mul_round_i64(frac, y2 - y1),
                )
            }
        }
    }
}

/// Computes `round(r * scale)` in pure integer arithmetic (`BigInt` intermediate to avoid overflow).
fn rational_mul_round_i64(r: Rational, scale: i64) -> i64 {
    let num = i128::from(*r.numer()) * i128::from(scale);
    let den = i128::from(*r.denom());
    if den == 0 {
        return 0;
    }
    let rounded = if num >= 0 {
        (num + den / 2) / den
    } else {
        (num - den / 2) / den
    };
    rounded as i64
}

/// Computes `round(val * scale / max_val)` for non-negative `BigRational` values in pure exact arithmetic.
fn big_rational_scale_i64(val: &BigRational, max_val: &BigRational, scale: i64) -> i64 {
    if max_val.is_zero() || scale == 0 {
        return 0;
    }
    let frac = val / max_val;
    let scaled = frac * BigRational::from_integer(BigInt::from(scale));
    let num = scaled.numer();
    let den = scaled.denom();
    let half = den / BigInt::from(2);
    let rounded = if num.is_negative() {
        (num - half) / den
    } else {
        (num + half) / den
    };
    rounded.to_i64().unwrap_or(0)
}

/// Proportional horizontal x-coordinates on `[x_left, x_right]` with minimum separation guard
/// preserving strict left-to-right order.
fn compute_line_xs(coords: &[Distance], x_left: i64, x_right: i64) -> Vec<i64> {
    let n = coords.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![(x_left + x_right) / 2];
    }
    let span = x_right - x_left;
    let max_c = *coords.last().unwrap_or(&1).max(&1);
    let mut xs: Vec<i64> = coords
        .iter()
        .map(|&c| x_left + (c * span) / max_c)
        .collect();

    let min_gap = (span / ((n as i64 - 1).max(1))).min(46);
    // Forward pass: enforce minimum spacing.
    for i in 1..n {
        if xs[i] < xs[i - 1] + min_gap {
            xs[i] = xs[i - 1] + min_gap;
        }
    }
    // If pushed past x_right, pull back proportionally from the right.
    if xs[n - 1] > x_right {
        xs[n - 1] = x_right;
        for i in (0..(n - 1)).rev() {
            if xs[i] > xs[i + 1] - min_gap {
                xs[i] = xs[i + 1] - min_gap;
            }
        }
    }
    xs
}

/// Deterministic crossing-free 2D layout for a weighted tree:
/// - Star (`max_deg == n - 1`): hub at center, leaves radially spaced with weight-modulated radii.
/// - Path (`max_deg <= 2`): horizontal weighted line layout.
/// - General branching tree: layered top-down tree rooted at canonical center.
fn compute_tree_layout(tree: &TreeMetric, width: i64, height: i64) -> (Vec<(i64, i64)>, bool) {
    let n = tree.num_vertices();
    if n == 0 {
        return (Vec::new(), false);
    }
    if n == 1 {
        return (vec![(width / 2, height / 2)], true);
    }

    let mut adj: Vec<Vec<(VertexId, Distance)>> = vec![Vec::new(); n];
    for &(u, v, w) in tree.edges() {
        adj[u].push((v, w));
        adj[v].push((u, w));
    }
    for nbrs in &mut adj {
        nbrs.sort_by_key(|&(v, _)| v);
    }

    let max_deg = adj.iter().map(Vec::len).max().unwrap_or(0);

    // 1. Path tree (every degree <= 2): render horizontally with proportional distances.
    if max_deg <= 2 {
        let start = (0..n).find(|&v| adj[v].len() == 1).unwrap_or(0);
        let mut order = Vec::with_capacity(n);
        let mut dists = Vec::with_capacity(n);
        let mut prev = usize::MAX;
        let mut cur = start;
        let mut acc = 0;
        loop {
            order.push(cur);
            dists.push(acc);
            let next = adj[cur].iter().find(|&&(nbr, _)| nbr != prev).copied();
            match next {
                Some((nxt, w)) => {
                    prev = cur;
                    cur = nxt;
                    acc += w;
                }
                None => break,
            }
        }
        let xs = compute_line_xs(&dists, 42, width - 42);
        let cy = height / 2 + 2;
        let mut coords = vec![(0, 0); n];
        for (idx, &v) in order.iter().enumerate() {
            coords[v] = (xs[idx], cy);
        }
        return (coords, true);
    }

    // 2. Star tree (center has degree n - 1): radial layout around hub.
    if max_deg == n - 1 {
        let center_v = (0..n).find(|&v| adj[v].len() == n - 1).unwrap_or(0);
        let cx = width / 2;
        let cy = height / 2 + 4;
        let mut coords = vec![(cx, cy); n];
        let leaves = &adj[center_v];
        let max_w = leaves.iter().map(|&(_, w)| w).max().unwrap_or(1).max(1);
        for (i, &(leaf, w)) in leaves.iter().enumerate() {
            let (dx, dy) = circle_unit_1000(leaves.len(), i);
            let r = 44 + (16 * w) / max_w;
            coords[leaf] = (cx + (r * dx) / 1000, cy + (r * dy) / 1000);
        }
        return (coords, false);
    }

    // 3. General branching tree: pick canonical center minimizing unweighted BFS depth
    // (tie-break highest degree, then lowest vertex ID) and lay out top-down by subtree leaf width.
    let root = (0..n)
        .min_by_key(|&v| {
            let max_depth = bfs_max_depth(&adj, v);
            (max_depth, usize::MAX - adj[v].len(), v)
        })
        .unwrap_or(0);

    let mut parent = vec![usize::MAX; n];
    let mut depth = vec![0usize; n];
    let mut children: Vec<Vec<VertexId>> = vec![Vec::new(); n];
    let mut queue = VecDeque::new();
    queue.push_back(root);
    while let Some(u) = queue.pop_front() {
        for &(v, _) in &adj[u] {
            if v != parent[u] {
                parent[v] = u;
                depth[v] = depth[u] + 1;
                children[u].push(v);
                queue.push_back(v);
            }
        }
    }

    let max_depth = depth.iter().copied().max().unwrap_or(1).max(1);
    let total_leaves = (children.iter().filter(|c| c.is_empty()).count() as i64).max(1);
    let mut leaf_slot = 0i64;

    struct TreeLayoutCtx<'a> {
        children: &'a [Vec<VertexId>],
        depth: &'a [usize],
        max_depth: usize,
        total_leaves: i64,
        x_left: i64,
        x_right: i64,
        y_top: i64,
        y_bot: i64,
    }

    let ctx = TreeLayoutCtx {
        children: &children,
        depth: &depth,
        max_depth,
        total_leaves,
        x_left: 44,
        x_right: width - 44,
        y_top: 34,
        y_bot: height - 24,
    };
    let mut coords = vec![(0, 0); n];

    fn assign_positions(
        u: VertexId,
        ctx: &TreeLayoutCtx<'_>,
        leaf_slot: &mut i64,
        coords: &mut [(i64, i64)],
    ) -> i64 {
        let y =
            ctx.y_top + ((ctx.depth[u] as i64) * (ctx.y_bot - ctx.y_top)) / (ctx.max_depth as i64);
        if ctx.children[u].is_empty() {
            let x = if ctx.total_leaves == 1 {
                (ctx.x_left + ctx.x_right) / 2
            } else {
                ctx.x_left + (*leaf_slot * (ctx.x_right - ctx.x_left)) / (ctx.total_leaves - 1)
            };
            *leaf_slot += 1;
            coords[u] = (x, y);
            return x;
        }
        let mut first_x = 0;
        let mut last_x = 0;
        for (i, &c) in ctx.children[u].iter().enumerate() {
            let cx = assign_positions(c, ctx, leaf_slot, coords);
            if i == 0 {
                first_x = cx;
            }
            last_x = cx;
        }
        let x = (first_x + last_x) / 2;
        coords[u] = (x, y);
        x
    }

    assign_positions(root, &ctx, &mut leaf_slot, &mut coords);
    (coords, false)
}

fn bfs_max_depth(adj: &[Vec<(VertexId, Distance)>], start: VertexId) -> usize {
    let n = adj.len();
    let mut dist = vec![usize::MAX; n];
    dist[start] = 0;
    let mut q = VecDeque::new();
    q.push_back(start);
    let mut best = 0;
    while let Some(u) = q.pop_front() {
        best = best.max(dist[u]);
        for &(v, _) in &adj[u] {
            if dist[v] == usize::MAX {
                dist[v] = dist[u] + 1;
                q.push_back(v);
            }
        }
    }
    best
}

fn render_visual_trace_svg(witness: &Witness, trace: &VisualTrace) -> String {
    let layout = MetricLayout::compute(&trace.metric, trace.algorithm);
    let num_rows = trace.rows.len() as i64;
    let has_dist_matrix = matches!(trace.metric, MetricSpace::General(_));
    let header_h: i64 = if has_dist_matrix { 142 } else { 118 };
    let prog_h: i64 = 104;
    let col_hdr_h: i64 = 28;
    let top_rows_y: i64 = header_h + 10 + prog_h + 12 + col_hdr_h + 4;
    let total_h: i64 = top_rows_y + num_rows * (layout.cell_h + ROW_GAP) + 18;

    let step_x = MARGIN_X;
    let k_x = step_x + STEP_COL_W + COL_GAP;
    let k1_x = k_x + CELL_W + COL_GAP;
    let cost_x = k1_x + CELL_W + COL_GAP;

    let mut svg = String::with_capacity(32 * 1024);
    let _ = writeln!(
        svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{TOTAL_W}" height="{total_h}" viewBox="0 0 {TOTAL_W} {total_h}">"##
    );
    let _ = writeln!(
        svg,
        r##"  <rect width="{TOTAL_W}" height="{total_h}" fill="#f8fafc"/>"##
    );

    // Arrowhead markers for each server color + virtual motion.
    let _ = writeln!(svg, "  <defs>");
    for (idx, color) in SERVER_COLORS.iter().enumerate() {
        let _ = writeln!(
            svg,
            r##"    <marker id="arr-{idx}" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse"><path d="M 0 1 L 10 5 L 0 9 z" fill="{color}"/></marker>"##
        );
    }
    let _ = writeln!(
        svg,
        r##"    <marker id="arr-virt" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="5" markerHeight="5" orient="auto-start-reverse"><path d="M 0 1 L 10 5 L 0 9 z" fill="#64748b"/></marker>"##
    );
    let _ = writeln!(svg, "  </defs>");

    let _ = writeln!(
        svg,
        r##"  <style>
    .title {{ font: bold 15px monospace; fill: #0f172a; }}
    .subtitle {{ font: 11px monospace; fill: #334155; }}
    .col-hdr {{ font: bold 12px monospace; fill: #1e293b; }}
    .step-lbl {{ font: bold 12px monospace; fill: #0f172a; }}
    .req-lbl {{ font: bold 11px monospace; fill: #b45309; }}
    .v-lbl {{ font: bold 10px monospace; fill: #0f172a; }}
    .w-lbl {{ font: 9px monospace; fill: #475569; }}
    .srv-lbl {{ font: bold 9px monospace; fill: #ffffff; }}
    .virt-lbl {{ font: bold 8px monospace; fill: #0f172a; }}
    .anno {{ font: 9px monospace; fill: #334155; }}
    .cost-txt {{ font: 10px monospace; fill: #1e293b; }}
    .cost-bold {{ font: bold 11px monospace; fill: #0f172a; }}
    .cost-bad {{ font: bold 11px monospace; fill: #b91c1c; }}
    .cost-good {{ font: bold 11px monospace; fill: #15803d; }}
    .badge-txt {{ font: bold 9px monospace; fill: #ffffff; }}
    .legend {{ font: 10px monospace; fill: #334155; }}
    .mat-txt {{ font: 9px monospace; fill: #475569; }}
  </style>"##
    );

    // 1. Header Banner & Legend
    draw_header(&mut svg, witness, trace, header_h);

    // 2. Cumulative Cost Progression Strip
    let prog_y = header_h + 10;
    draw_cost_progression_strip(
        &mut svg,
        witness,
        trace,
        MARGIN_X,
        prog_y,
        TOTAL_W - MARGIN_X * 2,
        prog_h,
    );

    // 3. Column Headers
    let col_hdr_y = prog_y + prog_h + 12;
    draw_column_headers(
        &mut svg, witness, step_x, k_x, k1_x, cost_x, col_hdr_y, col_hdr_h,
    );

    // 4. Step-by-Step Metric Trace Rows
    for (row_idx, row) in trace.rows.iter().enumerate() {
        let ry = top_rows_y + (row_idx as i64) * (layout.cell_h + ROW_GAP);
        draw_step_row(
            &mut svg, witness, trace, &layout, row, step_x, k_x, k1_x, cost_x, ry,
        );
    }

    let _ = writeln!(svg, "</svg>");
    svg
}

fn draw_header(svg: &mut String, witness: &Witness, trace: &VisualTrace, header_h: i64) {
    let box_w = TOTAL_W - MARGIN_X * 2;
    let _ = writeln!(
        svg,
        r##"  <rect x="{MARGIN_X}" y="8" width="{box_w}" height="{}" rx="6" fill="#ffffff" stroke="#cbd5e1" stroke-width="1"/>"##,
        header_h - 8
    );

    let tag_str = match witness.tie_break_tag {
        TieBreakTag::Strict => "strict",
        TieBreakTag::TieDependent => "tie_dependent",
        TieBreakTag::Unchecked => "unchecked",
    };
    let algo_display = match trace.algorithm {
        AlgorithmKind::Balance => "balance (alpha=1)",
        AlgorithmKind::Balance2 => "balance2 (alpha=2)",
        other => other.as_str(),
    };
    let cycle_note = if let Some((s, e)) = trace.in_seq_cycle {
        format!("yes (steps t={s}..t={e})")
    } else if trace.block_repeat_cycle {
        "yes (on block repeat)".to_string()
    } else {
        "no".to_string()
    };

    let _ = writeln!(
        svg,
        r##"  <text x="{}" y="28" class="title">Algorithm Trace: {}  [{} on {} (|M|={}), k={} -&gt; {}]</text>"##,
        MARGIN_X + 12,
        escape_xml(&witness.id),
        escape_xml(algo_display),
        escape_xml(&witness.metric.kind),
        witness.metric.n,
        witness.k,
        witness.k + 1
    );
    if !trace.is_anomaly {
        let badge_w = 248i64;
        let badge_x = TOTAL_W - MARGIN_X - badge_w - 10;
        let _ = writeln!(
            svg,
            r##"  <rect x="{badge_x}" y="13" width="{badge_w}" height="20" rx="4" fill="#fee2e2" stroke="#dc2626" stroke-width="1.5"/>"##
        );
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="27" text-anchor="middle" font-family="monospace" font-size="10" font-weight="bold" fill="#991b1b">NON-ANOMALY (cost_{{k+1}} &lt;= cost_k)</text>"##,
            badge_x + badge_w / 2
        );
    }
    let _ = writeln!(
        svg,
        r##"  <text x="{}" y="46" class="subtitle">Init: {} | Cost: {} -&gt; {} | Ratio rho = {} | Delta = {} | Tag: {} | Cycle: {} | Seed: {}</text>"##,
        MARGIN_X + 12,
        witness.init_mode,
        escape_xml(&witness.metrics.cost_k),
        escape_xml(&witness.metrics.cost_k1),
        escape_xml(&witness.metrics.ratio),
        escape_xml(&witness.metrics.additive_diff),
        tag_str,
        escape_xml(&cycle_note),
        witness.seed
    );

    // Sequence line with anomaly-origin step emphasized via bracket marker.
    let mut seq_parts = Vec::with_capacity(witness.sequence.len());
    for (idx, &v) in witness.sequence.iter().enumerate() {
        let t = idx + 1;
        if trace.anomaly_origin_step == Some(t) {
            seq_parts.push(format!("*t{t}:v{v}*"));
        } else {
            seq_parts.push(format!("t{t}:v{v}"));
        }
    }
    let origin_summary = match (trace.first_diverge_step, trace.anomaly_origin_step) {
        (Some(d), Some(o)) if d != o => {
            format!("First diverge: t={d} | Anomaly origin (Delta&gt;0): t={o}")
        }
        (_, Some(o)) => format!("Anomaly origin (Delta&gt;0): t={o}"),
        _ => "No anomaly crossover".to_string(),
    };
    let _ = writeln!(
        svg,
        r##"  <text x="{}" y="64" class="subtitle">Sequence (len={}): [{}]  |  {}</text>"##,
        MARGIN_X + 12,
        witness.sequence.len(),
        escape_xml(&seq_parts.join(", ")),
        origin_summary
    );

    // Legend row
    let ly = 86;
    let mut lx = MARGIN_X + 12;
    for s in 0..=witness.k {
        let color = SERVER_COLORS[s % SERVER_COLORS.len()];
        let is_extra = s == witness.k;
        let dash = if is_extra {
            r##" stroke="#0f172a" stroke-width="1.2" stroke-dasharray="2,2""##
        } else {
            ""
        };
        let _ = writeln!(
            svg,
            r##"  <rect x="{lx}" y="{}" width="22" height="14" rx="4" fill="{color}"{dash}/>"##,
            ly - 10
        );
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="{}" text-anchor="middle" class="srv-lbl">s{s}</text>"##,
            lx + 11,
            ly
        );
        let label = if is_extra { "extra" } else { "" };
        if !label.is_empty() {
            let _ = writeln!(
                svg,
                r##"  <text x="{}" y="{}" class="legend">(extra)</text>"##,
                lx + 26,
                ly
            );
            lx += 76;
        } else {
            lx += 30;
        }
    }

    // Request ring legend
    lx += 8;
    let _ = writeln!(
        svg,
        r##"  <circle cx="{}" cy="{}" r="6" fill="#fef3c7" stroke="#d97706" stroke-width="2"/>"##,
        lx + 6,
        ly - 3
    );
    let _ = writeln!(
        svg,
        r##"  <text x="{}" y="{ly}" class="legend">request r_t</text>"##,
        lx + 17
    );
    lx += 94;

    if trace.algorithm == AlgorithmKind::LazyDc {
        let dy = ly - 3;
        let _ = writeln!(
            svg,
            r##"  <polygon points="{},{} {},{} {},{} {},{}" fill="#ffffff" stroke="#2563eb" stroke-width="1.8"/>"##,
            lx + 6,
            dy - 5,
            lx + 11,
            dy,
            lx + 6,
            dy + 5,
            lx + 1,
            dy
        );
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="{ly}" class="legend">virtual v_i</text>"##,
            lx + 17
        );
        lx += 92;
    }

    // Status badge legends
    draw_pill_badge(svg, lx, ly - 10, 58, 14, "#d97706", "DIVERGE");
    lx += 64;
    draw_pill_badge(svg, lx, ly - 10, 58, 14, "#dc2626", "PENALTY");
    lx += 64;
    draw_pill_badge(svg, lx, ly - 10, 96, 14, "#991b1b", "ANOMALY ORIGIN");
    lx += 102;
    if witness.cycle_detected {
        draw_pill_badge(svg, lx, ly - 10, 52, 14, "#7c3aed", "CYCLE");
    }

    // Compact distance matrix strip for general metrics (PLAN.md §6.4.3).
    if let MetricSpace::General(g) = &trace.metric {
        let n = g.num_vertices();
        let mut mat_line = String::from("Exact distances d(u,v): ");
        for u in 0..n {
            if u > 0 {
                mat_line.push_str("  |  ");
            }
            let row_vals: Vec<String> = (0..n).map(|v| g.dist(u, v).to_string()).collect();
            let _ = write!(mat_line, "v{u}:[{}]", row_vals.join(","));
        }
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="126" class="mat-txt">{}</text>"##,
            MARGIN_X + 12,
            escape_xml(&mat_line)
        );
    } else if let MetricSpace::Line(line) = &trace.metric {
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="106" class="mat-txt">1D Line coordinates: {:?}</text>"##,
            MARGIN_X + 12,
            line.coordinates()
        );
    } else if let MetricSpace::Tree(tree) = &trace.metric {
        let edge_desc: Vec<String> = tree
            .edges()
            .iter()
            .map(|(u, v, w)| format!("(v{u}-v{v}: w={w})"))
            .collect();
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="106" class="mat-txt">Tree edges: {}</text>"##,
            MARGIN_X + 12,
            escape_xml(&edge_desc.join(", "))
        );
    } else {
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="106" class="mat-txt">Uniform metric K_{}: all pairwise distances d(u,v) = 1 for u != v</text>"##,
            MARGIN_X + 12,
            witness.metric.n
        );
    }
}

fn draw_cost_progression_strip(
    svg: &mut String,
    witness: &Witness,
    trace: &VisualTrace,
    x: i64,
    y: i64,
    w: i64,
    h: i64,
) {
    let _ = writeln!(
        svg,
        r##"  <rect x="{x}" y="{y}" width="{w}" height="{h}" rx="6" fill="#ffffff" stroke="#cbd5e1" stroke-width="1"/>"##
    );
    let _ = writeln!(
        svg,
        r##"  <text x="{}" y="{}" class="col-hdr">Cumulative Cost Progression: k={} (blue) vs k+1={} (red)</text>"##,
        x + 12,
        y + 18,
        witness.k,
        witness.k + 1
    );

    let plot_x = x + 64;
    let plot_y = y + 26;
    let plot_w = w - 150;
    let plot_h = h - 46;
    let steps = witness.sequence.len();

    let _ = writeln!(
        svg,
        r##"  <rect x="{plot_x}" y="{plot_y}" width="{plot_w}" height="{plot_h}" fill="#f8fafc" stroke="#e2e8f0" stroke-width="1"/>"##
    );

    let mut max_cost = BigRational::zero();
    for row in &trace.rows {
        if row.side_k.cum_cost() > &max_cost {
            max_cost = row.side_k.cum_cost().clone();
        }
        if row.side_k1.cum_cost() > &max_cost {
            max_cost = row.side_k1.cum_cost().clone();
        }
    }
    if max_cost.is_zero() {
        max_cost = BigRational::from_integer(BigInt::from(1));
    }

    let x_for = |t: usize| -> i64 {
        if steps == 0 {
            plot_x
        } else {
            plot_x + (t as i64 * plot_w) / (steps as i64)
        }
    };
    let y_for = |val: &BigRational| -> i64 {
        plot_y + plot_h - big_rational_scale_i64(val, &max_cost, plot_h - 6) - 3
    };

    // Shade intervals where cum_{k+1}(t) > cum_k(t).
    for pair in trace.rows.windows(2) {
        let a = &pair[0];
        let b = &pair[1];
        if a.cum_delta.is_positive() || b.cum_delta.is_positive() {
            let x1 = x_for(a.step);
            let x2 = x_for(b.step);
            let y1_k = y_for(a.side_k.cum_cost());
            let y1_k1 = y_for(a.side_k1.cum_cost());
            let y2_k = y_for(b.side_k.cum_cost());
            let y2_k1 = y_for(b.side_k1.cum_cost());
            let _ = writeln!(
                svg,
                r##"  <polygon points="{x1},{y1_k1} {x2},{y2_k1} {x2},{y2_k} {x1},{y1_k}" fill="#fecaca" fill-opacity="0.55"/>"##
            );
        }
    }

    // Vertical grid & thinned step labels for readability on long sequences.
    let label_stride = if steps <= 24 {
        1
    } else if steps <= 48 {
        2
    } else if steps <= 90 {
        5
    } else {
        10
    };
    for t in 0..=steps {
        let xt = x_for(t);
        let is_major = t == 0 || t == steps || t % label_stride == 0;
        let stroke = if is_major { "#e2e8f0" } else { "#f1f5f9" };
        let _ = writeln!(
            svg,
            r##"  <line x1="{xt}" y1="{plot_y}" x2="{xt}" y2="{}" stroke="{stroke}" stroke-width="1"/>"##,
            plot_y + plot_h
        );
        if is_major && (t == 0 || t == steps || steps.saturating_sub(t) >= label_stride.div_ceil(2))
        {
            let _ = writeln!(
                svg,
                r##"  <text x="{xt}" y="{}" text-anchor="middle" class="w-lbl">t={t}</text>"##,
                plot_y + plot_h + 12
            );
        }
    }

    // Y-axis endpoints.
    let _ = writeln!(
        svg,
        r##"  <text x="{}" y="{}" text-anchor="end" class="w-lbl">0</text>"##,
        plot_x - 6,
        plot_y + plot_h
    );
    let _ = writeln!(
        svg,
        r##"  <text x="{}" y="{}" text-anchor="end" class="w-lbl">{}</text>"##,
        plot_x - 6,
        plot_y + 9,
        escape_xml(&compact_rational(&max_cost))
    );

    // Anomaly origin vertical dashed line.
    if let Some(origin_t) = trace.anomaly_origin_step {
        let xo = x_for(origin_t);
        let _ = writeln!(
            svg,
            r##"  <line x1="{xo}" y1="{plot_y}" x2="{xo}" y2="{}" stroke="#991b1b" stroke-width="1.5" stroke-dasharray="4,2"/>"##,
            plot_y + plot_h
        );
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="{}" class="cost-bad">t={origin_t} (Delta&gt;0)</text>"##,
            (xo + 4).min(plot_x + plot_w - 86),
            plot_y + 12
        );
    }

    // Polylines for cum_k (blue) and cum_{k+1} (red).
    let mut pts_k = String::new();
    let mut pts_k1 = String::new();
    for (idx, row) in trace.rows.iter().enumerate() {
        let xt = x_for(row.step);
        let yk = y_for(row.side_k.cum_cost());
        let yk1 = y_for(row.side_k1.cum_cost());
        if idx > 0 {
            pts_k.push(' ');
            pts_k1.push(' ');
        }
        let _ = write!(pts_k, "{xt},{yk}");
        let _ = write!(pts_k1, "{xt},{yk1}");
    }
    let _ = writeln!(
        svg,
        r##"  <polyline fill="none" stroke="#2563eb" stroke-width="2.2" points="{pts_k}"/>"##
    );
    let _ = writeln!(
        svg,
        r##"  <polyline fill="none" stroke="#dc2626" stroke-width="2.2" points="{pts_k1}"/>"##
    );
    for row in &trace.rows {
        let xt = x_for(row.step);
        let yk = y_for(row.side_k.cum_cost());
        let yk1 = y_for(row.side_k1.cum_cost());
        let _ = writeln!(
            svg,
            r##"  <circle cx="{xt}" cy="{yk}" r="2.8" fill="#2563eb"/>"##
        );
        let _ = writeln!(
            svg,
            r##"  <circle cx="{xt}" cy="{yk1}" r="2.8" fill="#dc2626"/>"##
        );
    }

    // Final cost callout on right of strip.
    if let Some(last) = trace.rows.last() {
        let rx = plot_x + plot_w + 10;
        let _ = writeln!(
            svg,
            r##"  <text x="{rx}" y="{}" class="cost-txt" fill="#2563eb">k:   {}</text>"##,
            plot_y + 20,
            escape_xml(&compact_rational(last.side_k.cum_cost()))
        );
        let _ = writeln!(
            svg,
            r##"  <text x="{rx}" y="{}" class="cost-bad">k+1: {}</text>"##,
            plot_y + 36,
            escape_xml(&compact_rational(last.side_k1.cum_cost()))
        );
        let delta_cls = if last.cum_delta.is_positive() {
            "cost-bad"
        } else if last.cum_delta.is_negative() {
            "cost-good"
        } else {
            "cost-bold"
        };
        let _ = writeln!(
            svg,
            r##"  <text x="{rx}" y="{}" class="{delta_cls}">Δ = {}</text>"##,
            plot_y + 52,
            escape_xml(&signed_rational(&last.cum_delta))
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_column_headers(
    svg: &mut String,
    witness: &Witness,
    step_x: i64,
    k_x: i64,
    k1_x: i64,
    cost_x: i64,
    y: i64,
    h: i64,
) {
    let cols = [
        (step_x, STEP_COL_W, "Step &amp; Request".to_string()),
        (
            k_x,
            CELL_W,
            format!(
                "k = {} Servers on Metric (total = {})",
                witness.k,
                escape_xml(&witness.metrics.cost_k)
            ),
        ),
        (
            k1_x,
            CELL_W,
            format!(
                "k + 1 = {} Servers on Metric (total = {})",
                witness.k + 1,
                escape_xml(&witness.metrics.cost_k1)
            ),
        ),
        (cost_x, COST_COL_W, "Step Cost &amp; Running Δ".to_string()),
    ];
    for (cx, cw, label) in cols {
        let _ = writeln!(
            svg,
            r##"  <rect x="{cx}" y="{y}" width="{cw}" height="{h}" rx="4" fill="#e2e8f0" stroke="#cbd5e1" stroke-width="1"/>"##
        );
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="{}" text-anchor="middle" class="col-hdr">{label}</text>"##,
            cx + cw / 2,
            y + 18
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_step_row(
    svg: &mut String,
    witness: &Witness,
    trace: &VisualTrace,
    layout: &MetricLayout,
    row: &StepRow,
    step_x: i64,
    k_x: i64,
    k1_x: i64,
    cost_x: i64,
    ry: i64,
) {
    let h = layout.cell_h;
    let (row_bg, row_stroke, stroke_w) = if row.is_anomaly_origin {
        ("#fef2f2", "#dc2626", "2")
    } else if row.is_penalty {
        ("#fff5f5", "#f87171", "1.4")
    } else if row.is_first_diverge {
        ("#fffbeb", "#f59e0b", "1.4")
    } else {
        ("#ffffff", "#cbd5e1", "1")
    };

    // Column 1: Step & Request + Badges
    let _ = writeln!(
        svg,
        r##"  <rect x="{step_x}" y="{ry}" width="{STEP_COL_W}" height="{h}" rx="5" fill="{row_bg}" stroke="{row_stroke}" stroke-width="{stroke_w}"/>"##
    );
    if row.step == 0 {
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="{}" class="step-lbl">t = 0 (Init)</text>"##,
            step_x + 10,
            ry + 24
        );
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="{}" class="anno">{}</text>"##,
            step_x + 10,
            ry + 42,
            witness.init_mode
        );
    } else {
        let req = row.request.unwrap_or(0);
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="{}" class="step-lbl">t = {}</text>"##,
            step_x + 10,
            ry + 24,
            row.step
        );
        let req_extra = match &trace.metric {
            MetricSpace::Line(line) => format!(" (x={})", line.coord(req)),
            _ => String::new(),
        };
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="{}" class="req-lbl">req = v{req}{req_extra}</text>"##,
            step_x + 10,
            ry + 42
        );
    }

    let mut badge_y = ry + 54;
    if row.is_anomaly_origin {
        draw_pill_badge(
            svg,
            step_x + 10,
            badge_y,
            112,
            16,
            "#991b1b",
            "ANOMALY ORIGIN",
        );
        badge_y += 20;
    }
    if row.is_first_diverge {
        draw_pill_badge(svg, step_x + 10, badge_y, 72, 16, "#d97706", "DIVERGE");
        badge_y += 20;
    }
    if row.is_penalty {
        let label = format!("PENALTY +{}", compact_rational(&row.step_delta));
        draw_pill_badge(svg, step_x + 10, badge_y, 112, 16, "#dc2626", &label);
        badge_y += 20;
    } else if row.is_advantage {
        let label = format!("SAVE {}", compact_rational(&row.step_delta));
        draw_pill_badge(svg, step_x + 10, badge_y, 96, 16, "#16a34a", &label);
        badge_y += 20;
    }
    if let Some((cs, ce)) = trace.in_seq_cycle {
        if row.step == cs {
            draw_pill_badge(svg, step_x + 10, badge_y, 92, 16, "#7c3aed", "CYCLE START");
        } else if row.step == ce {
            draw_pill_badge(svg, step_x + 10, badge_y, 88, 16, "#7c3aed", "CYCLE END");
        } else if row.step > cs && row.step < ce {
            draw_pill_badge(svg, step_x + 10, badge_y, 72, 16, "#8b5cf6", "IN CYCLE");
        }
    }

    // Column 2 & Column 3: k-server and (k+1)-server Metric Snapshots
    draw_metric_snapshot(
        svg,
        witness,
        trace,
        layout,
        &row.side_k,
        row.request,
        false,
        k_x,
        ry,
        row_stroke,
        stroke_w,
    );
    draw_metric_snapshot(
        svg,
        witness,
        trace,
        layout,
        &row.side_k1,
        row.request,
        true,
        k1_x,
        ry,
        row_stroke,
        stroke_w,
    );

    // Column 4: Per-Step Cost & Running Cumulative Delta
    let _ = writeln!(
        svg,
        r##"  <rect x="{cost_x}" y="{ry}" width="{COST_COL_W}" height="{h}" rx="5" fill="{row_bg}" stroke="{row_stroke}" stroke-width="{stroke_w}"/>"##
    );
    let cx = cost_x + 10;
    let sc_k = compact_rational(row.side_k.step_cost());
    let sc_k1 = compact_rational(row.side_k1.step_cost());
    let cum_k = compact_rational(row.side_k.cum_cost());
    let cum_k1 = compact_rational(row.side_k1.cum_cost());
    let sd = signed_rational(&row.step_delta);
    let cd = signed_rational(&row.cum_delta);

    let _ = writeln!(
        svg,
        r##"  <text x="{cx}" y="{}" class="cost-txt">Step k:   +{}</text>"##,
        ry + 24,
        escape_xml(&sc_k)
    );
    let _ = writeln!(
        svg,
        r##"  <text x="{cx}" y="{}" class="cost-txt">Step k+1: +{}</text>"##,
        ry + 40,
        escape_xml(&sc_k1)
    );
    let sd_class = if row.step_delta.is_positive() {
        "cost-bad"
    } else if row.step_delta.is_negative() {
        "cost-good"
    } else {
        "cost-txt"
    };
    let _ = writeln!(
        svg,
        r##"  <text x="{cx}" y="{}" class="{sd_class}">Step δ_t: {}</text>"##,
        ry + 58,
        escape_xml(&sd)
    );
    let _ = writeln!(
        svg,
        r##"  <line x1="{cx}" y1="{}" x2="{}" y2="{}" stroke="#e2e8f0" stroke-width="1"/>"##,
        ry + 68,
        cost_x + COST_COL_W - 10,
        ry + 68
    );
    let _ = writeln!(
        svg,
        r##"  <text x="{cx}" y="{}" class="cost-txt">Cum k:    {}</text>"##,
        ry + 86,
        escape_xml(&cum_k)
    );
    let _ = writeln!(
        svg,
        r##"  <text x="{cx}" y="{}" class="cost-txt">Cum k+1:  {}</text>"##,
        ry + 102,
        escape_xml(&cum_k1)
    );
    let cd_class = if row.cum_delta.is_positive() {
        "cost-bad"
    } else if row.cum_delta.is_negative() {
        "cost-good"
    } else {
        "cost-bold"
    };
    let _ = writeln!(
        svg,
        r##"  <text x="{cx}" y="{}" class="{cd_class}">Cum Δ(t): {}</text>"##,
        ry + 122,
        escape_xml(&cd)
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_metric_snapshot(
    svg: &mut String,
    witness: &Witness,
    trace: &VisualTrace,
    layout: &MetricLayout,
    snapshot: &SnapshotState,
    request: Option<VertexId>,
    is_k1: bool,
    ox: i64,
    oy: i64,
    border_color: &str,
    border_width: &str,
) {
    let h = layout.cell_h;
    let _ = writeln!(
        svg,
        r##"  <rect x="{ox}" y="{oy}" width="{CELL_W}" height="{h}" rx="5" fill="#ffffff" stroke="{border_color}" stroke-width="{border_width}"/>"##
    );

    // 1. Draw metric edges & exact weight labels.
    draw_metric_edges(svg, &trace.metric, layout, ox, oy);

    // 2. Highlight request vertex r_t.
    if let Some(req) = request {
        let (rx, ry) = layout.coords[req];
        let _ = writeln!(
            svg,
            r##"  <g class="anim-req-ring" data-req="{req}" data-cx="{}" data-cy="{}">"##,
            ox + rx,
            oy + ry
        );
        let _ = writeln!(
            svg,
            r##"    <circle cx="{}" cy="{}" r="16" fill="#fef3c7" stroke="#d97706" stroke-width="2.2"/>"##,
            ox + rx,
            oy + ry
        );
        let _ = writeln!(svg, "  </g>");
    }

    // 3. Draw algorithm-specific overlay (servers, movement arrows, virtual servers / probabilities).
    match snapshot {
        SnapshotState::Deterministic(det) => {
            draw_det_snapshot_overlay(svg, witness, trace, layout, det, request, is_k1, ox, oy);
        }
        SnapshotState::Harmonic(harm) => {
            draw_harmonic_snapshot_overlay(svg, trace, layout, harm, request, ox, oy);
        }
    }
}

fn draw_metric_edges(
    svg: &mut String,
    metric: &MetricSpace,
    layout: &MetricLayout,
    ox: i64,
    oy: i64,
) {
    let n = metric.num_vertices();
    if matches!(metric, MetricSpace::Uniform(_)) {
        // Light clique lines + K_n badge.
        for &(u, v, _, _) in &layout.edges {
            let (x1, y1) = layout.coords[u];
            let (x2, y2) = layout.coords[v];
            let _ = writeln!(
                svg,
                r##"  <line x1="{}" y1="{}" x2="{}" y2="{}" stroke="#e2e8f0" stroke-width="1"/>"##,
                ox + x1,
                oy + y1,
                ox + x2,
                oy + y2
            );
        }
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="{}" class="w-lbl">K_{n} (d=1)</text>"##,
            ox + 8,
            oy + 14
        );
        return;
    }

    // Draw non-essential chords first (dashed & light), then essential edges with weight pills.
    for &(u, v, w, is_essential) in &layout.edges {
        let (x1, y1) = layout.coords[u];
        let (x2, y2) = layout.coords[v];
        if !is_essential {
            let _ = writeln!(
                svg,
                r##"  <line x1="{}" y1="{}" x2="{}" y2="{}" stroke="#e2e8f0" stroke-width="1" stroke-dasharray="3,3"/>"##,
                ox + x1,
                oy + y1,
                ox + x2,
                oy + y2
            );
            continue;
        }
        let _ = writeln!(
            svg,
            r##"  <line x1="{}" y1="{}" x2="{}" y2="{}" stroke="#94a3b8" stroke-width="1.8"/>"##,
            ox + x1,
            oy + y1,
            ox + x2,
            oy + y2
        );

        // Midpoint label (offset slightly downward on horizontal lines or slightly perpendicular on 2D).
        let mut mx = (x1 + x2) / 2;
        let mut my = (y1 + y2) / 2;
        if layout.is_horizontal {
            my += 13;
        } else {
            // Offset slightly away from metric center to reduce chord-label collisions.
            let dx = mx - layout.center.0;
            let dy = my - layout.center.1;
            if dx.abs() + dy.abs() > 4 {
                mx += (dx * 8) / (dx.abs() + dy.abs());
                my += (dy * 8) / (dx.abs() + dy.abs());
            } else {
                my -= 7;
            }
        }
        let w_str = w.to_string();
        let pill_w = (w_str.len() as i64 * 6 + 6).max(16);
        let _ = writeln!(
            svg,
            r##"  <rect x="{}" y="{}" width="{pill_w}" height="12" rx="3" fill="#ffffff" fill-opacity="0.9"/>"##,
            ox + mx - pill_w / 2,
            oy + my - 9
        );
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="{}" text-anchor="middle" class="w-lbl">{w_str}</text>"##,
            ox + mx,
            oy + my
        );
    }
}

fn draw_vertices(
    svg: &mut String,
    metric: &MetricSpace,
    layout: &MetricLayout,
    request: Option<VertexId>,
    ox: i64,
    oy: i64,
) {
    for (v, &(vx, vy)) in layout.coords.iter().enumerate() {
        let is_req = request == Some(v);
        let fill = if is_req { "#fef3c7" } else { "#f1f5f9" };
        let stroke = if is_req { "#b45309" } else { "#475569" };
        let _ = writeln!(
            svg,
            r##"  <circle cx="{}" cy="{}" r="11" fill="{fill}" stroke="{stroke}" stroke-width="1.6"/>"##,
            ox + vx,
            oy + vy
        );
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="{}" text-anchor="middle" class="v-lbl">v{v}</text>"##,
            ox + vx,
            oy + vy + 3
        );
        if let MetricSpace::Line(line) = metric {
            let _ = writeln!(
                svg,
                r##"  <text x="{}" y="{}" text-anchor="middle" class="w-lbl">x={}</text>"##,
                ox + vx,
                oy + vy + 22,
                line.coord(v)
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_det_snapshot_overlay(
    svg: &mut String,
    witness: &Witness,
    trace: &VisualTrace,
    layout: &MetricLayout,
    det: &DetSnapshot,
    request: Option<VertexId>,
    is_k1: bool,
    ox: i64,
    oy: i64,
) {
    // 1. Movement arrow (drawn underneath vertices/tokens for crispness) or HIT badge.
    if let (Some(srv), Some(from_v), Some(to_v)) = (det.moved_server, det.moved_from, request) {
        if from_v != to_v {
            let color_idx = srv % SERVER_COLORS.len();
            let color = SERVER_COLORS[color_idx];
            let (x1, y1) = layout.coords[from_v];
            let (x2, y2) = layout.coords[to_v];
            let (cx, cy, lx, ly) = compute_arc_control(x1, y1, x2, y2, layout.is_horizontal);
            let _ = writeln!(
                svg,
                r##"  <g class="anim-move-arc" data-srv="{srv}" data-from="{from_v}" data-to="{to_v}" data-x1="{}" data-y1="{}" data-cx="{}" data-cy="{}" data-x2="{}" data-y2="{}">"##,
                ox + x1,
                oy + y1,
                ox + cx,
                oy + cy,
                ox + x2,
                oy + y2
            );
            let _ = writeln!(
                svg,
                r##"    <path class="anim-arc-path" d="M {},{} Q {},{} {},{}" fill="none" stroke="{color}" stroke-width="2.2" marker-end="url(#arr-{color_idx})"/>"##,
                ox + x1,
                oy + y1,
                ox + cx,
                oy + cy,
                ox + x2,
                oy + y2
            );
            let cost_str = compact_rational(&det.step_cost);
            let lbl = format!("s{srv}(+{cost_str})");
            let pill_w = (lbl.len() as i64 * 6 + 8).max(40);
            let _ = writeln!(svg, r##"    <g class="anim-arc-label">"##);
            let _ = writeln!(
                svg,
                r##"      <rect x="{}" y="{}" width="{pill_w}" height="14" rx="4" fill="#ffffff" stroke="{color}" stroke-width="1"/>"##,
                ox + lx - pill_w / 2,
                oy + ly - 10
            );
            let _ = writeln!(
                svg,
                r##"      <text x="{}" y="{}" text-anchor="middle" font-family="monospace" font-size="9" font-weight="bold" fill="{color}">{lbl}</text>"##,
                ox + lx,
                oy + ly
            );
            let _ = writeln!(svg, "    </g>");
            let _ = writeln!(svg, "  </g>");
        }
    } else if det.is_hit
        && let Some(req) = request
    {
        let (rx, ry) = layout.coords[req];
        let bx = (ox + rx + 14).min(ox + CELL_W - 58);
        let by = (oy + ry - 20).max(oy + 4);
        let _ = writeln!(svg, r##"  <g class="anim-hit-badge">"##);
        draw_pill_badge(svg, bx, by, 52, 14, "#16a34a", "HIT +0");
        let _ = writeln!(svg, "  </g>");
    }

    // 2. Vertices on top of edges/arrows.
    draw_vertices(svg, &trace.metric, layout, request, ox, oy);

    // 3. Physical server tokens clustered cleanly around/above each occupied vertex.
    let mut by_vertex: Vec<Vec<usize>> = vec![Vec::new(); trace.metric.num_vertices()];
    for (s_idx, &v) in det.servers.iter().enumerate() {
        // For paging in colocated warm-up, only draw occupied slots on vertices so empty slots
        // aren't confused with cached pages (empty slots are shown in the queue strip below).
        if let AlgoStepAnnotation::Paging { slots_ordered, .. } = &det.annotation {
            let is_occ = slots_ordered
                .iter()
                .any(|&(slot, _, occ)| slot == s_idx && occ);
            if !is_occ {
                continue;
            }
        }
        if v < by_vertex.len() {
            by_vertex[v].push(s_idx);
        }
    }

    for (v, srvs) in by_vertex.iter().enumerate() {
        if srvs.is_empty() {
            continue;
        }
        let (vx, vy) = layout.coords[v];
        let count = srvs.len() as i64;
        let tok_w = 20i64;
        let gap = 2i64;
        let total_w = count * tok_w + (count - 1) * gap;
        let start_x = (ox + vx - total_w / 2).clamp(ox + 4, ox + CELL_W - total_w - 4);
        let tok_y = if layout.is_horizontal {
            oy + vy - 28
        } else if vy <= layout.center.1 {
            (oy + vy - 26).max(oy + 4)
        } else {
            (oy + vy + 13).min(oy + layout.metric_h - 16)
        };
        for (i, &s_idx) in srvs.iter().enumerate() {
            let color = SERVER_COLORS[s_idx % SERVER_COLORS.len()];
            let tx = start_x + (i as i64) * (tok_w + gap);
            let is_extra = is_k1 && s_idx == witness.k;
            let dash = if is_extra {
                r##" stroke="#0f172a" stroke-width="1.2" stroke-dasharray="2,2""##
            } else {
                r##" stroke="#ffffff" stroke-width="1""##
            };
            let _ = writeln!(
                svg,
                r##"  <g class="anim-srv" data-srv="{s_idx}" data-vertex="{v}" data-x="{tx}" data-y="{tok_y}" data-cx="{}" data-cy="{}">"##,
                tx + tok_w / 2,
                tok_y + 7
            );
            let _ = writeln!(
                svg,
                r##"    <rect x="{tx}" y="{tok_y}" width="{tok_w}" height="14" rx="4" fill="{color}"{dash}/>"##
            );
            let _ = writeln!(
                svg,
                r##"    <text x="{}" y="{}" text-anchor="middle" class="srv-lbl">s{s_idx}</text>"##,
                tx + tok_w / 2,
                tok_y + 10
            );
            let _ = writeln!(svg, "  </g>");
        }
    }

    // 4. Lazy DC virtual server diamonds + dashed virtual motion lines.
    match &det.annotation {
        AlgoStepAnnotation::LazyDcLine {
            prev_virtual,
            virtual_pos,
            ..
        } => {
            if let MetricSpace::Line(line) = &trace.metric {
                let vy = oy + layout.coords[0].1 + 36;
                for (i, &vp) in virtual_pos.iter().enumerate() {
                    let x_new = ox + layout.line_rational_x(line.coordinates(), vp);
                    let color = SERVER_COLORS[i % SERVER_COLORS.len()];
                    if let Some(&pv) = prev_virtual.get(i)
                        && pv != vp
                    {
                        let x_old = ox + layout.line_rational_x(line.coordinates(), pv);
                        let _ = writeln!(
                            svg,
                            r##"  <line class="anim-virt-line" data-virt="{i}" x1="{x_old}" y1="{vy}" x2="{x_new}" y2="{vy}" stroke="{color}" stroke-width="1.4" stroke-dasharray="3,2" marker-end="url(#arr-virt)"/>"##
                        );
                    }
                    let y_off = (i as i64 % 2) * 10;
                    draw_virtual_diamond(svg, x_new, vy + y_off, color, i, &compact_ratio(vp));
                }
            }
        }
        AlgoStepAnnotation::LazyDcTree {
            prev_virtual,
            virtual_pos,
            ..
        } => {
            if let MetricSpace::Tree(tree) = &trace.metric {
                for (i, &vp) in virtual_pos.iter().enumerate() {
                    let (nx, ny) = layout.tree_point_xy(tree, vp);
                    let color = SERVER_COLORS[i % SERVER_COLORS.len()];
                    if let Some(&pv) = prev_virtual.get(i)
                        && pv != vp
                    {
                        let (px, py) = layout.tree_point_xy(tree, pv);
                        let _ = writeln!(
                            svg,
                            r##"  <line class="anim-virt-line" data-virt="{i}" x1="{}" y1="{}" x2="{}" y2="{}" stroke="{color}" stroke-width="1.3" stroke-dasharray="3,2"/>"##,
                            ox + px,
                            oy + py,
                            ox + nx,
                            oy + ny
                        );
                    }
                    let dy_off = (i as i64 - (virtual_pos.len() as i64) / 2) * 5;
                    draw_virtual_diamond(svg, ox + nx, oy + ny + dy_off, color, i, "");
                }
            }
        }
        _ => {}
    }

    // 5. Algorithm-specific footer strip inside the cell.
    draw_det_footer(svg, trace, layout, det, ox, oy);
}

fn draw_virtual_diamond(
    svg: &mut String,
    cx: i64,
    cy: i64,
    color: &str,
    idx: usize,
    coord_lbl: &str,
) {
    let r = 6i64;
    let _ = writeln!(
        svg,
        r##"  <g class="anim-virt" data-virt="{idx}" data-cx="{cx}" data-cy="{cy}">"##
    );
    let _ = writeln!(
        svg,
        r##"    <polygon points="{},{} {},{} {},{} {},{}" fill="#ffffff" stroke="{color}" stroke-width="1.8"/>"##,
        cx,
        cy - r,
        cx + r,
        cy,
        cx,
        cy + r,
        cx - r,
        cy
    );
    let txt = if coord_lbl.is_empty() {
        format!("v{idx}")
    } else {
        format!("v{idx}={coord_lbl}")
    };
    let _ = writeln!(
        svg,
        r##"    <text x="{cx}" y="{}" text-anchor="middle" class="virt-lbl">{}</text>"##,
        cy + 14,
        escape_xml(&txt)
    );
    let _ = writeln!(svg, "  </g>");
}

fn draw_det_footer(
    svg: &mut String,
    trace: &VisualTrace,
    layout: &MetricLayout,
    det: &DetSnapshot,
    ox: i64,
    oy: i64,
) {
    let fy = oy + layout.metric_h;
    let fh = layout.cell_h - layout.metric_h;
    let _ = writeln!(
        svg,
        r##"  <line x1="{}" y1="{fy}" x2="{}" y2="{fy}" stroke="#e2e8f0" stroke-width="1"/>"##,
        ox + 4,
        ox + CELL_W - 4
    );

    match &det.annotation {
        AlgoStepAnnotation::Paging {
            slots_ordered,
            action,
        } => {
            // Line 1: Cache queue strip (oldest -> newest)
            let mut sx = ox + 8;
            let sy = fy + 16;
            let _ = writeln!(
                svg,
                r##"  <text x="{sx}" y="{sy}" class="anno">Queue (old-&gt;new):</text>"##
            );
            sx += 102;
            for &(slot, v, occ) in slots_ordered {
                let (bg, fg, txt) = if occ {
                    (
                        SERVER_COLORS[slot % SERVER_COLORS.len()],
                        "#ffffff",
                        format!("s{slot}:v{v}"),
                    )
                } else {
                    ("#e2e8f0", "#475569", format!("s{slot}:∅"))
                };
                let _ = writeln!(
                    svg,
                    r##"  <g class="anim-queue-slot" data-slot="{slot}" data-x="{sx}" data-y="{sy}">"##
                );
                let _ = writeln!(
                    svg,
                    r##"    <rect x="{sx}" y="{}" width="44" height="15" rx="3" fill="{bg}"/>"##,
                    sy - 11
                );
                let _ = writeln!(
                    svg,
                    r##"    <text x="{}" y="{sy}" text-anchor="middle" font-family="monospace" font-size="9" font-weight="bold" fill="{fg}">{txt}</text>"##,
                    sx + 22
                );
                let _ = writeln!(svg, "  </g>");
                sx += 48;
            }
            // Line 2: Paging action
            let act_str = match action {
                PagingAction::Init => "Init cache state".to_string(),
                PagingAction::Hit => "Action: HIT (no eviction)".to_string(),
                PagingAction::FillEmpty { slot } => {
                    format!("Action: FILL empty slot s{slot}")
                }
                PagingAction::Evict {
                    slot,
                    evicted_vertex,
                } => format!("Action: EVICT oldest s{slot} (dropped v{evicted_vertex})"),
            };
            let _ = writeln!(
                svg,
                r##"  <text x="{}" y="{}" class="anno">{}</text>"##,
                ox + 8,
                fy + fh - 8,
                escape_xml(&act_str)
            );
        }
        AlgoStepAnnotation::Greedy { distances, tied } => {
            let text = if distances.is_empty() {
                if det.is_hit {
                    "Greedy: lazy HIT (cost 0)".to_string()
                } else {
                    format!("Init servers: {:?}", det.servers)
                }
            } else {
                let d_list: Vec<String> = distances
                    .iter()
                    .enumerate()
                    .map(|(i, d)| format!("s{i}={d}"))
                    .collect();
                let tie_str = if *tied { " [tie->lowest idx]" } else { "" };
                let chosen = det
                    .moved_server
                    .map(|i| format!(" -> s{i}"))
                    .unwrap_or_default();
                format!("d(s,req): {}{chosen}{tie_str}", d_list.join(", "))
            };
            let _ = writeln!(
                svg,
                r##"  <text x="{}" y="{}" class="anno">{}</text>"##,
                ox + 8,
                fy + 19,
                escape_xml(&truncate_str(&text, 66))
            );
        }
        AlgoStepAnnotation::LazyDcLine {
            virtual_pos,
            arrived_virtual,
            tied,
            ..
        } => {
            let v_list: Vec<String> = virtual_pos
                .iter()
                .enumerate()
                .map(|(i, &r)| format!("v{i}={}", compact_ratio(r)))
                .collect();
            let arr_str = match arrived_virtual {
                Some(i) => {
                    let t_note = if *tied { " [tie]" } else { "" };
                    let p_note = if det.is_hit {
                        " (phys HIT)"
                    } else {
                        " -> phys move"
                    };
                    format!(" | arr: v{i}{t_note}{p_note}")
                }
                None => String::new(),
            };
            let text = format!("V:[{}]{arr_str}", v_list.join(", "));
            let _ = writeln!(
                svg,
                r##"  <text x="{}" y="{}" class="anno">{}</text>"##,
                ox + 8,
                fy + 19,
                escape_xml(&truncate_str(&text, 66))
            );
        }
        AlgoStepAnnotation::LazyDcTree {
            virtual_pos,
            arrived_virtual,
            tied,
            ..
        } => {
            let tree = trace.metric.as_tree();
            let v_list: Vec<String> = virtual_pos
                .iter()
                .enumerate()
                .map(|(i, &p)| format!("v{i}={}", format_tree_point(tree, p)))
                .collect();
            let arr_str = match arrived_virtual {
                Some(i) => {
                    let t_note = if *tied { " [tie]" } else { "" };
                    format!(" | arr: v{i}{t_note}")
                }
                None => String::new(),
            };
            let text = format!("V:[{}]{arr_str}", v_list.join(", "));
            let _ = writeln!(
                svg,
                r##"  <text x="{}" y="{}" class="anno">{}</text>"##,
                ox + 8,
                fy + 19,
                escape_xml(&truncate_str(&text, 66))
            );
        }
        AlgoStepAnnotation::Balance {
            alpha,
            cum_costs,
            candidate_scores,
            tied,
        } => {
            let c_list: Vec<String> = cum_costs
                .iter()
                .enumerate()
                .map(|(i, c)| format!("c{i}={c}"))
                .collect();
            let text = if candidate_scores.is_empty() {
                if det.is_hit {
                    format!("HIT | cum: [{}]", c_list.join(", "))
                } else {
                    format!("Init | cum: [{}]", c_list.join(", "))
                }
            } else {
                let sc_list: Vec<String> = candidate_scores
                    .iter()
                    .enumerate()
                    .map(|(i, &sc)| format!("s{i}={}", compact_ratio(sc)))
                    .collect();
                let tie_str = if *tied { " [tie]" } else { "" };
                format!(
                    "c+{}d:[{}]{tie_str} | c':[{}]",
                    compact_ratio(*alpha),
                    sc_list.join(","),
                    c_list.join(",")
                )
            };
            let _ = writeln!(
                svg,
                r##"  <text x="{}" y="{}" class="anno">{}</text>"##,
                ox + 8,
                fy + 19,
                escape_xml(&truncate_str(&text, 66))
            );
        }
        AlgoStepAnnotation::Wfa {
            candidate_scores,
            tied,
        } => {
            let text = if candidate_scores.is_empty() {
                if det.is_hit {
                    "WFA: lazy HIT (work function updated)".to_string()
                } else {
                    format!("WFA init servers: {:?}", det.servers)
                }
            } else {
                let sc_list: Vec<String> = candidate_scores
                    .iter()
                    .enumerate()
                    .map(|(i, d)| format!("s{i}={d}"))
                    .collect();
                let chosen = det
                    .moved_server
                    .map(|i| format!(" -> s{i}"))
                    .unwrap_or_default();
                let tie_str = if *tied { " [tie]" } else { "" };
                format!("w+d: [{}]{chosen}{tie_str}", sc_list.join(", "))
            };
            let _ = writeln!(
                svg,
                r##"  <text x="{}" y="{}" class="anno">{}</text>"##,
                ox + 8,
                fy + 19,
                escape_xml(&truncate_str(&text, 66))
            );
        }
    }
}

fn draw_harmonic_snapshot_overlay(
    svg: &mut String,
    trace: &VisualTrace,
    layout: &MetricLayout,
    harm: &HarmonicSnapshot,
    request: Option<VertexId>,
    ox: i64,
    oy: i64,
) {
    // 1. Vertices
    draw_vertices(svg, &trace.metric, layout, request, ox, oy);

    // 2. Exact marginal occupancy badge on every vertex with non-zero mass.
    for (v, occ) in harm.vertex_occupancy.iter().enumerate() {
        if occ.is_zero() {
            continue;
        }
        let (vx, vy) = layout.coords[v];
        let label = format!("E={}", compact_rational(occ));
        let pill_w = (label.len() as i64 * 6 + 8).max(28);
        let bx = (ox + vx - pill_w / 2).clamp(ox + 4, ox + CELL_W - pill_w - 4);
        let by = if layout.is_horizontal {
            oy + vy - 28
        } else if vy <= layout.center.1 {
            (oy + vy - 26).max(oy + 4)
        } else {
            (oy + vy + 13).min(oy + layout.metric_h - 16)
        };
        let _ = writeln!(
            svg,
            r##"  <g class="anim-harm" data-vertex="{v}" data-val="{}" data-cx="{}" data-cy="{}">"##,
            escape_xml(&label),
            bx + pill_w / 2,
            by + 7
        );
        let _ = writeln!(
            svg,
            r##"    <rect x="{bx}" y="{by}" width="{pill_w}" height="14" rx="4" fill="#0891b2"/>"##
        );
        let _ = writeln!(
            svg,
            r##"    <text x="{}" y="{}" text-anchor="middle" class="srv-lbl">{}</text>"##,
            bx + pill_w / 2,
            by + 10,
            escape_xml(&label)
        );
        let _ = writeln!(svg, "  </g>");
    }

    // 3. Footer: top reachable configurations with exact probabilities + expected step cost.
    let fy = oy + layout.metric_h;
    let _ = writeln!(
        svg,
        r##"  <line x1="{}" y1="{fy}" x2="{}" y2="{fy}" stroke="#e2e8f0" stroke-width="1"/>"##,
        ox + 4,
        ox + CELL_W - 4
    );
    let top_n = 3usize;
    let mut parts: Vec<String> = harm
        .distribution
        .iter()
        .take(top_n)
        .map(|(cfg, prob)| format!("{cfg:?}:{}", compact_rational(prob)))
        .collect();
    if harm.distribution.len() > top_n {
        parts.push(format!("+{} more", harm.distribution.len() - top_n));
    }
    let text = format!("P: {}", parts.join(" | "));
    let _ = writeln!(
        svg,
        r##"  <text x="{}" y="{}" class="anno">{}</text>"##,
        ox + 8,
        fy + 19,
        escape_xml(&truncate_str(&text, 66))
    );
}

/// Computes quadratic Bezier control point `(cx, cy)` and label position `(lx, ly)`
/// for a directed movement arrow from `(x1, y1)` to `(x2, y2)` in pure integer arithmetic.
fn compute_arc_control(
    x1: i64,
    y1: i64,
    x2: i64,
    y2: i64,
    is_horizontal: bool,
) -> (i64, i64, i64, i64) {
    let mx = (x1 + x2) / 2;
    let my = (y1 + y2) / 2;
    if is_horizontal {
        let lift = (24 + (x2 - x1).abs() / 10).min(48);
        let cy = my - lift;
        // Quadratic Bezier midpoint at t=0.5 is (P0 + 2*C + P1)/4 = (M + C)/2.
        let ly = (my + cy) / 2 - 4;
        return (mx, cy, mx, ly);
    }
    let dx = x2 - x1;
    let dy = y2 - y1;
    let norm = (dx.abs() + dy.abs()).max(1);
    let offset = 22i64;
    let cx = mx - (dy * offset) / norm;
    let cy = my + (dx * offset) / norm;
    let lx = (mx + cx) / 2;
    let ly = (my + cy) / 2;
    (cx, cy, lx, ly)
}

fn draw_pill_badge(svg: &mut String, x: i64, y: i64, w: i64, h: i64, fill: &str, label: &str) {
    let _ = writeln!(
        svg,
        r##"  <rect x="{x}" y="{y}" width="{w}" height="{h}" rx="4" fill="{fill}"/>"##
    );
    let _ = writeln!(
        svg,
        r##"  <text x="{}" y="{}" text-anchor="middle" class="badge-txt">{}</text>"##,
        x + w / 2,
        y + h - 4,
        escape_xml(label)
    );
}

pub(crate) fn format_tree_point(tree: Option<&TreeMetric>, p: TreePoint) -> String {
    match p {
        TreePoint::Vertex(v) => format!("v{v}"),
        TreePoint::Edge { edge_id, offset } => {
            if let Some(t) = tree {
                let (u, v, w) = t.edges()[edge_id];
                format!("e({u}-{v})@{}/{w}", compact_ratio(offset))
            } else {
                format!("e{edge_id}@{}", compact_ratio(offset))
            }
        }
    }
}

pub(crate) fn compact_ratio(r: Rational) -> String {
    if *r.denom() == 1 {
        r.numer().to_string()
    } else {
        format!("{}/{}", r.numer(), r.denom())
    }
}

pub(crate) fn compact_rational(r: &BigRational) -> String {
    let full = format_big_rational(r);
    full.strip_suffix("/1").unwrap_or(&full).to_string()
}

pub(crate) fn signed_rational(r: &BigRational) -> String {
    let body = compact_rational(r);
    if r.is_positive() {
        format!("+{body}")
    } else {
        body
    }
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max_chars.saturating_sub(3)).collect();
        format!("{cut}...")
    }
}

pub(crate) fn escape_xml(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
