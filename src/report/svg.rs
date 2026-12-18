//! Self-contained, pure-integer SVG step-by-step server trajectory visualizer.
//!
//! Produces a stacked dual-panel comparison plot (`k` servers on top, `k + 1` servers
//! on bottom) across steps `0..=|sigma|`, highlighting requests `r_t`, server index
//! trajectories, and exact step costs without using any floating-point arithmetic.

use std::fmt::Write;

use crate::metric::VertexId;
use crate::search::{TieBreakTag, Witness};

const SERVER_COLORS: &[&str] = &[
    "#2563eb", // blue
    "#dc2626", // red
    "#16a34a", // green
    "#d97706", // amber
    "#9333ea", // purple
    "#0891b2", // cyan
    "#db2777", // pink
];

/// Renders a standalone SVG trajectory visualization for `witness`.
pub fn render_trajectory_svg(witness: &Witness) -> String {
    let steps = witness.trace.len();
    let n = witness.metric.n.max(1);

    // Pure-integer layout constants (pixels).
    let left_pad: i64 = 90;
    let right_pad: i64 = 40;
    let step_dx: i64 = if steps <= 12 {
        64
    } else if steps <= 24 {
        44
    } else {
        32
    };
    let plot_w: i64 = ((steps as i64).max(1) * step_dx).max(360);
    let width: i64 = left_pad + plot_w + right_pad;

    let header_h: i64 = 84;
    let panel_h: i64 = (n as i64 * 42).clamp(160, 280);
    let panel_gap: i64 = 72;
    let footer_h: i64 = 76;
    let top_panel_y: i64 = header_h + 24;
    let bot_panel_y: i64 = top_panel_y + panel_h + panel_gap;
    let height: i64 = bot_panel_y + panel_h + footer_h;

    let x_for_step = |t: usize| -> i64 {
        if steps == 0 {
            left_pad
        } else {
            left_pad + (t as i64 * plot_w) / (steps as i64)
        }
    };

    // Map vertices to vertical coordinates within [panel_y + 18, panel_y + panel_h - 18].
    // For 1D line metrics, scale proportionally to exact integer coordinates.
    let y_for_vertex = |panel_y: i64, v: VertexId| -> i64 {
        let usable_h = panel_h - 36;
        let top = panel_y + 18;
        if n <= 1 {
            return top + usable_h / 2;
        }
        if let Some(coords) = &witness.metric.coordinates
            && coords.len() == n
        {
            let max_c = *coords.last().unwrap_or(&1);
            if max_c > 0 {
                // Place coordinate 0 at the bottom and max_c at the top.
                return top + usable_h - (coords[v] * usable_h) / max_c;
            }
        }
        top + usable_h - ((v as i64) * usable_h) / ((n - 1) as i64)
    };

    let mut svg = String::new();
    let _ = writeln!(
        svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">"##
    );
    let _ = writeln!(
        svg,
        r##"  <rect width="{width}" height="{height}" fill="#ffffff"/>"##
    );
    let _ = writeln!(
        svg,
        r##"  <style>
    .title {{ font: bold 16px monospace; fill: #0f172a; }}
    .subtitle {{ font: 12px monospace; fill: #334155; }}
    .panel-title {{ font: bold 13px monospace; fill: #1e293b; }}
    .axis-label {{ font: 11px monospace; fill: #475569; }}
    .cost-label {{ font: 10px monospace; fill: #b91c1c; }}
    .legend {{ font: 11px monospace; fill: #334155; }}
  </style>"##
    );

    let tag_str = match witness.tie_break_tag {
        TieBreakTag::Strict => "strict",
        TieBreakTag::TieDependent => "tie_dependent",
        TieBreakTag::Unchecked => "unchecked",
    };

    // Header
    let _ = writeln!(
        svg,
        r##"  <text x="20" y="28" class="title">Witness: {} ({}, {}, k={} -> {})</text>"##,
        escape_xml(&witness.id),
        escape_xml(&witness.algorithm),
        escape_xml(&witness.metric.kind),
        witness.k,
        witness.k + 1
    );
    let _ = writeln!(
        svg,
        r##"  <text x="20" y="48" class="subtitle">Init: {} | Cost: {} -> {} | Ratio rho = {} | Delta = {} | Tag: {} | Cycle: {}</text>"##,
        witness.init_mode,
        escape_xml(&witness.metrics.cost_k),
        escape_xml(&witness.metrics.cost_k1),
        escape_xml(&witness.metrics.ratio),
        escape_xml(&witness.metrics.additive_diff),
        tag_str,
        witness.cycle_detected
    );
    let _ = writeln!(
        svg,
        r##"  <text x="20" y="66" class="subtitle">Sequence (len={}): {:?}</text>"##,
        witness.sequence.len(),
        witness.sequence
    );

    // Draw both panels: k servers (top) and k + 1 servers (bottom).
    draw_panel(
        &mut svg,
        witness,
        true,
        top_panel_y,
        panel_h,
        left_pad,
        plot_w,
        &x_for_step,
        &y_for_vertex,
    );
    draw_panel(
        &mut svg,
        witness,
        false,
        bot_panel_y,
        panel_h,
        left_pad,
        plot_w,
        &x_for_step,
        &y_for_vertex,
    );

    // Legend in footer
    let legend_y = height - 22;
    let mut lx = 20;
    for s in 0..=(witness.k) {
        let color = SERVER_COLORS[s % SERVER_COLORS.len()];
        let label = if s == witness.k {
            format!("s{s} (extra)")
        } else {
            format!("s{s}")
        };
        let _ = writeln!(
            svg,
            r##"  <line x1="{lx}" y1="{}" x2="{}" y2="{}" stroke="{color}" stroke-width="3"/>"##,
            legend_y - 4,
            lx + 18,
            legend_y - 4
        );
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="{legend_y}" class="legend">{label}</text>"##,
            lx + 24
        );
        lx += if s == witness.k { 104 } else { 54 };
    }
    let _ = writeln!(
        svg,
        r##"  <circle cx="{}" cy="{}" r="5" fill="none" stroke="#111827" stroke-width="2"/>"##,
        lx + 10,
        legend_y - 4
    );
    let _ = writeln!(
        svg,
        r##"  <text x="{}" y="{legend_y}" class="legend">request r_t</text>"##,
        lx + 22
    );

    let _ = writeln!(svg, "</svg>");
    svg
}

#[allow(clippy::too_many_arguments)]
fn draw_panel<FX, FY>(
    svg: &mut String,
    witness: &Witness,
    is_k_panel: bool,
    panel_y: i64,
    panel_h: i64,
    left_pad: i64,
    plot_w: i64,
    x_for_step: &FX,
    y_for_vertex: &FY,
) where
    FX: Fn(usize) -> i64,
    FY: Fn(i64, VertexId) -> i64,
{
    let n = witness.metric.n;
    let steps = witness.trace.len();
    let num_servers = if is_k_panel { witness.k } else { witness.k + 1 };
    let panel_label = if is_k_panel {
        format!(
            "k = {} servers (total cost = {})",
            witness.k, witness.metrics.cost_k
        )
    } else {
        format!(
            "k + 1 = {} servers (total cost = {})",
            witness.k + 1,
            witness.metrics.cost_k1
        )
    };

    let _ = writeln!(
        svg,
        r##"  <text x="{left_pad}" y="{}" class="panel-title">{}</text>"##,
        panel_y - 8,
        escape_xml(&panel_label)
    );
    let _ = writeln!(
        svg,
        r##"  <rect x="{left_pad}" y="{panel_y}" width="{plot_w}" height="{panel_h}" fill="#f8fafc" stroke="#cbd5e1" stroke-width="1"/>"##
    );

    // Horizontal grid lines + vertex labels.
    for v in 0..n {
        let y = y_for_vertex(panel_y, v);
        let _ = writeln!(
            svg,
            r##"  <line x1="{left_pad}" y1="{y}" x2="{}" y2="{y}" stroke="#e2e8f0" stroke-width="1"/>"##,
            left_pad + plot_w
        );
        let vlabel = if let Some(coords) = &witness.metric.coordinates {
            format!("v{v} (x={})", coords[v])
        } else {
            format!("v{v}")
        };
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="{}" text-anchor="end" class="axis-label">{vlabel}</text>"##,
            left_pad - 8,
            y + 4
        );
    }

    // Vertical step grid lines + step labels.
    for t in 0..=steps {
        let x = x_for_step(t);
        let _ = writeln!(
            svg,
            r##"  <line x1="{x}" y1="{panel_y}" x2="{x}" y2="{}" stroke="#f1f5f9" stroke-width="1"/>"##,
            panel_y + panel_h
        );
        let _ = writeln!(
            svg,
            r##"  <text x="{x}" y="{}" text-anchor="middle" class="axis-label">t={t}</text>"##,
            panel_y + panel_h + 15
        );
    }

    // Polylines for each server trajectory (slightly offset vertically by server index to keep co-located servers visible).
    let init_pos = if is_k_panel {
        &witness.initial_k
    } else {
        &witness.initial_k1
    };

    for s in 0..num_servers {
        let color = SERVER_COLORS[s % SERVER_COLORS.len()];
        let dy: i64 = (s as i64 - (num_servers as i64) / 2) * 3;
        let mut pts = String::new();
        let x0 = x_for_step(0);
        let y0 = y_for_vertex(panel_y, init_pos[s]) + dy;
        let _ = write!(pts, "{x0},{y0}");

        for (idx, step) in witness.trace.iter().enumerate() {
            let pos = if is_k_panel {
                step.servers_k[s]
            } else {
                step.servers_k1[s]
            };
            let xt = x_for_step(idx + 1);
            let yt = y_for_vertex(panel_y, pos) + dy;
            let _ = write!(pts, " {xt},{yt}");
        }

        let dash = if !is_k_panel && s == witness.k {
            r##" stroke-dasharray="6,3""##
        } else {
            ""
        };
        let _ = writeln!(
            svg,
            r##"  <polyline fill="none" stroke="{color}" stroke-width="2.5"{dash} points="{pts}"/>"##
        );

        // Node dots along the polyline.
        let _ = writeln!(
            svg,
            r##"  <circle cx="{x0}" cy="{y0}" r="3" fill="{color}"/>"##
        );
        for (idx, step) in witness.trace.iter().enumerate() {
            let pos = if is_k_panel {
                step.servers_k[s]
            } else {
                step.servers_k1[s]
            };
            let xt = x_for_step(idx + 1);
            let yt = y_for_vertex(panel_y, pos) + dy;
            let _ = writeln!(
                svg,
                r##"  <circle cx="{xt}" cy="{yt}" r="3" fill="{color}"/>"##
            );
        }
    }

    // Request rings & non-zero step cost annotations.
    for (idx, step) in witness.trace.iter().enumerate() {
        let xt = x_for_step(idx + 1);
        let yt = y_for_vertex(panel_y, step.request);
        let _ = writeln!(
            svg,
            r##"  <circle cx="{xt}" cy="{yt}" r="7" fill="none" stroke="#111827" stroke-width="1.8"/>"##
        );
        let cost_str = if is_k_panel {
            &step.step_cost_k
        } else {
            &step.step_cost_k1
        };
        if cost_str != "0/1" {
            let display_cost = cost_str.strip_suffix("/1").unwrap_or(cost_str);
            let _ = writeln!(
                svg,
                r##"  <text x="{xt}" y="{}" text-anchor="middle" class="cost-label">+{}</text>"##,
                panel_y + panel_h + 29,
                escape_xml(display_cost)
            );
        }
    }
}

fn escape_xml(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
