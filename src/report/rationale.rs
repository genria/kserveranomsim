//! Parser for `reports_llm/ANOMALY_FAMILIES.md` and zero-CDN offline LaTeX/Markdown-to-HTML
//! formatting for the interactive HTML trace explorer (PLAN.md §6.6).

use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs;
use std::path::Path;

use crate::report::svg::escape_xml;

/// Structured family metadata and mathematical rationale parsed from `ANOMALY_FAMILIES.md`
/// for a single LLM-synthesized witness.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FamilyRationale {
    /// Canonical witness ID (e.g., `llm_fifo_uniform_k3_belady_cycle`).
    pub witness_id: String,
    /// Full family heading title (without trailing classification parens).
    pub family_name: String,
    /// Short family label from the Master Summary Table (e.g., `1A. Belady Cycle`).
    pub short_name: String,
    /// Parent `(algorithm, metric)` section heading.
    pub section_heading: String,
    /// Growth class (`unbounded_cycle`, `unbounded_horizon`, or `bounded_length_weight_scaling`).
    pub growth_class: String,
    /// Raw Markdown/LaTeX asymptotic summary from the Master Summary Table.
    pub asymptotic_summary: String,
    /// Optional section-level context / unbounded-cycle analysis shared across families in a section.
    pub section_context: Option<String>,
    /// Primary mathematical rationale text (Markdown/LaTeX), when present on the family itself.
    pub rationale: Option<String>,
    /// Ordered `(label, markdown_body)` details parsed from the family bullet list.
    pub details: Vec<(String, String)>,
}

/// Collection of parsed LLM family rationales indexed by canonical `witness_id`.
#[derive(Debug, Clone, Default)]
pub struct AnomalyFamiliesIndex {
    /// Map from `witness_id` to its structured `FamilyRationale`.
    pub by_witness: BTreeMap<String, FamilyRationale>,
    /// Original Markdown source for full-page HTML rendering (`families.html`).
    pub raw_markdown: String,
}

impl AnomalyFamiliesIndex {
    /// Loads and parses an `ANOMALY_FAMILIES.md` file from disk.
    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        let md = fs::read_to_string(path)
            .map_err(|e| format!("failed to read '{}': {e}", path.display()))?;
        Ok(Self::parse(&md))
    }

    /// Parses `ANOMALY_FAMILIES.md` Markdown content into an indexed `AnomalyFamiliesIndex`.
    pub fn parse(markdown: &str) -> Self {
        let table_meta = parse_master_table(markdown);
        let mut by_witness: BTreeMap<String, FamilyRationale> = BTreeMap::new();

        let mut current_section_heading = String::new();
        let mut current_section_context: Vec<String> = Vec::new();
        let mut in_family = false;
        let mut cur_family_heading = String::new();
        let mut cur_family_lines: Vec<String> = Vec::new();

        let flush_family = |by_witness: &mut BTreeMap<String, FamilyRationale>,
                            section_heading: &str,
                            section_ctx: &[String],
                            fam_heading: &str,
                            fam_lines: &[String]| {
            if fam_heading.is_empty() {
                return;
            }
            let block_text = fam_lines.join("\n");
            let Some(witness_id) = extract_witness_id(&block_text) else {
                return;
            };
            let (clean_name, heading_growth) = split_family_heading(fam_heading);
            let details = parse_family_bullets(fam_lines);
            let rationale = details
                .iter()
                .find(|(lbl, _)| lbl.to_ascii_lowercase().contains("rationale"))
                .map(|(_, body)| body.clone());

            let (short_name, table_growth, asymptotic_summary) =
                table_meta.get(&witness_id).cloned().unwrap_or_default();

            let growth_class = if !table_growth.is_empty() {
                table_growth
            } else {
                heading_growth
            };
            let short_name = if !short_name.is_empty() {
                short_name
            } else {
                clean_name.clone()
            };
            let ctx_joined = section_ctx.join("\n").trim().to_string();
            let section_context = if ctx_joined.is_empty() {
                None
            } else {
                Some(ctx_joined)
            };

            by_witness.insert(
                witness_id.clone(),
                FamilyRationale {
                    witness_id,
                    family_name: clean_name,
                    short_name,
                    section_heading: section_heading.to_string(),
                    growth_class,
                    asymptotic_summary,
                    section_context,
                    rationale,
                    details,
                },
            );
        };

        for raw_line in markdown.lines() {
            let trimmed = raw_line.trim();
            if let Some(rest) = trimmed.strip_prefix("## ") {
                flush_family(
                    &mut by_witness,
                    &current_section_heading,
                    &current_section_context,
                    &cur_family_heading,
                    &cur_family_lines,
                );
                in_family = false;
                cur_family_heading.clear();
                cur_family_lines.clear();
                current_section_heading.clear();
                current_section_context.clear();
                let _ = rest;
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("### ") {
                flush_family(
                    &mut by_witness,
                    &current_section_heading,
                    &current_section_context,
                    &cur_family_heading,
                    &cur_family_lines,
                );
                in_family = false;
                cur_family_heading.clear();
                cur_family_lines.clear();
                current_section_heading = rest.trim().to_string();
                current_section_context.clear();
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("#### ") {
                flush_family(
                    &mut by_witness,
                    &current_section_heading,
                    &current_section_context,
                    &cur_family_heading,
                    &cur_family_lines,
                );
                in_family = true;
                cur_family_heading = rest.trim().to_string();
                cur_family_lines.clear();
                continue;
            }
            if trimmed == "---" {
                flush_family(
                    &mut by_witness,
                    &current_section_heading,
                    &current_section_context,
                    &cur_family_heading,
                    &cur_family_lines,
                );
                in_family = false;
                cur_family_heading.clear();
                cur_family_lines.clear();
                continue;
            }

            if in_family {
                cur_family_lines.push(raw_line.to_string());
            } else if !current_section_heading.is_empty() {
                current_section_context.push(raw_line.to_string());
            }
        }

        flush_family(
            &mut by_witness,
            &current_section_heading,
            &current_section_context,
            &cur_family_heading,
            &cur_family_lines,
        );

        // Fallback: if any witness appeared in the Master Summary Table without a dedicated `####`
        // block, preserve its table metadata so it still gets a rationale card.
        for (wid, (short_name, growth_class, asymptotic_summary)) in table_meta {
            by_witness.entry(wid.clone()).or_insert(FamilyRationale {
                witness_id: wid,
                family_name: short_name.clone(),
                short_name,
                section_heading: String::new(),
                growth_class,
                asymptotic_summary,
                section_context: None,
                rationale: None,
                details: Vec::new(),
            });
        }

        Self {
            by_witness,
            raw_markdown: markdown.to_string(),
        }
    }

    /// Returns the parsed rationale for `witness_id`, if present.
    pub fn get(&self, witness_id: &str) -> Option<&FamilyRationale> {
        self.by_witness.get(witness_id)
    }
}

/// Parses Master Summary Table rows into `witness_id -> (short_name, growth_class, asymptotic)`.
fn parse_master_table(markdown: &str) -> BTreeMap<String, (String, String, String)> {
    let mut map = BTreeMap::new();
    for line in markdown.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('|')
            || trimmed.starts_with("| :---")
            || trimmed.starts_with("| Family")
        {
            continue;
        }
        let Some(wid) = extract_witness_id(trimmed) else {
            continue;
        };
        let cells = split_markdown_table_cells(trimmed);
        if cells.len() >= 8 {
            let short_name = cells[0].trim_matches('*').trim().to_string();
            let growth_class = cells[6].trim_matches('`').trim().to_string();
            let asymptotic = cells[7].trim().to_string();
            map.insert(wid, (short_name, growth_class, asymptotic));
        }
    }
    map
}

/// Splits a Markdown table row on `|` while ignoring pipes inside `$...$` math spans
/// (such as `$|\sigma|$`) and backtick code spans.
fn split_markdown_table_cells(line: &str) -> Vec<String> {
    let inner = line.trim().trim_matches('|');
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut in_math = false;
    let mut in_code = false;
    let mut chars = inner.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\\'
            && let Some(&next) = chars.peek()
        {
            if next == '|' && !in_math && !in_code {
                chars.next();
                cur.push('|');
                continue;
            }
            cur.push(ch);
            cur.push(chars.next().unwrap());
            continue;
        }
        if ch == '`' && !in_math {
            in_code = !in_code;
            cur.push(ch);
        } else if ch == '$' && !in_code {
            in_math = !in_math;
            cur.push(ch);
        } else if ch == '|' && !in_math && !in_code {
            cells.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

/// Extracts the canonical witness ID from a link to `witnesses_llm/<id>.json` or
/// `trajectories/<id>.svg`.
fn extract_witness_id(text: &str) -> Option<String> {
    for (marker, suffix) in [("witnesses_llm/", ".json"), ("trajectories/", ".svg")] {
        if let Some(pos) = text.find(marker) {
            let rest = &text[pos + marker.len()..];
            if let Some(end) = rest.find(suffix) {
                let id = &rest[..end];
                if !id.is_empty()
                    && id
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                {
                    return Some(id.to_string());
                }
            }
        }
    }
    None
}

/// Splits a `#### Family 1A: Title (`distinct_nested`, `strict`, `unbounded_cycle`)` heading
/// into `(clean_title, growth_class)`.
fn split_family_heading(heading: &str) -> (String, String) {
    if let Some(open_idx) = heading.rfind('(')
        && heading.ends_with(')')
    {
        let title = heading[..open_idx].trim().to_string();
        let meta = &heading[open_idx + 1..heading.len() - 1];
        let growth = meta
            .split(',')
            .map(|s| s.trim().trim_matches('`'))
            .find(|&tok| {
                matches!(
                    tok,
                    "unbounded_cycle" | "unbounded_horizon" | "bounded_length_weight_scaling"
                )
            })
            .unwrap_or("")
            .to_string();
        return (title, growth);
    }
    (heading.trim().to_string(), String::new())
}

/// Parses `- **Label:** Body` bullets (including multi-line indented continuations such as
/// display math blocks `$$...$$`).
fn parse_family_bullets(lines: &[String]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in lines {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("- **")
            && let Some(end_bold) = rest.find("**")
        {
            let raw_label = rest[..end_bold].trim();
            let label = raw_label.trim_end_matches(':').trim().to_string();
            let after_bold = rest[end_bold + 2..].trim_start();
            let body = after_bold.strip_prefix(':').unwrap_or(after_bold).trim();
            let cleaned_body = strip_trailing_sample_links(body);
            out.push((label, cleaned_body));
            continue;
        }
        if !trimmed.is_empty()
            && let Some((_, last_body)) = out.last_mut()
        {
            last_body.push('\n');
            last_body.push_str(trimmed);
        }
    }
    out
}

/// Strips redundant `[Witness JSON](...) | [SVG Trace](...)` tails from `Verified sample` bullets
/// when shown inside the interactive trace page itself.
fn strip_trailing_sample_links(body: &str) -> String {
    if let Some(idx) = body.find("[Witness JSON](") {
        body[..idx].trim().to_string()
    } else {
        body.to_string()
    }
}

/// Renders a full `ANOMALY_FAMILIES.md` document into semantic offline HTML (zero external CDNs),
/// rewriting witness/SVG links to point into the interactive HTML site (`traces/<id>.html` and
/// `witnesses/<id>.json`).
pub fn render_families_markdown_to_html(markdown: &str, link_prefix: &str) -> String {
    let mut html = String::with_capacity(markdown.len() * 2);
    let lines: Vec<&str> = markdown.lines().collect();
    let mut i = 0usize;

    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }
        if trimmed == "---" {
            let _ = writeln!(html, "<hr class=\"doc-divider\"/>");
            i += 1;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("# ") {
            let _ = writeln!(
                html,
                "<h1 class=\"doc-h1\">{}</h1>",
                format_markdown_inline_to_html(rest, Some(link_prefix))
            );
            i += 1;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("## ") {
            let _ = writeln!(
                html,
                "<h2 class=\"doc-h2\">{}</h2>",
                format_markdown_inline_to_html(rest, Some(link_prefix))
            );
            i += 1;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("### ") {
            let _ = writeln!(
                html,
                "<h3 class=\"doc-h3\">{}</h3>",
                format_markdown_inline_to_html(rest, Some(link_prefix))
            );
            i += 1;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("#### ") {
            // Peek ahead for witness_id to attach a stable anchor id.
            let mut anchor_id = String::new();
            let mut j = i + 1;
            while j < lines.len() {
                let lt = lines[j].trim();
                if lt.starts_with('#') || lt == "---" {
                    break;
                }
                if let Some(wid) = extract_witness_id(lt) {
                    anchor_id = wid;
                    break;
                }
                j += 1;
            }
            if anchor_id.is_empty() {
                let _ = writeln!(
                    html,
                    "<h4 class=\"doc-h4\">{}</h4>",
                    format_markdown_inline_to_html(rest, Some(link_prefix))
                );
            } else {
                let _ = writeln!(
                    html,
                    "<h4 id=\"family-{}\" class=\"doc-h4\">{} <a class=\"inline-trace-btn\" href=\"{link_prefix}traces/{}.html\">Open Interactive Trace →</a></h4>",
                    escape_xml(&anchor_id),
                    format_markdown_inline_to_html(rest, Some(link_prefix)),
                    escape_xml(&anchor_id)
                );
            }
            i += 1;
            continue;
        }

        // Display math block `$$...$$`
        if trimmed.starts_with("$$") {
            let mut math_buf = String::new();
            if trimmed.len() >= 4 && trimmed.ends_with("$$") {
                math_buf.push_str(&trimmed[2..trimmed.len() - 2]);
                i += 1;
            } else {
                math_buf.push_str(trimmed.trim_start_matches("$$"));
                i += 1;
                while i < lines.len() {
                    let lt = lines[i].trim();
                    if lt.ends_with("$$") {
                        math_buf.push(' ');
                        math_buf.push_str(lt.trim_end_matches("$$"));
                        i += 1;
                        break;
                    }
                    math_buf.push(' ');
                    math_buf.push_str(lt);
                    i += 1;
                }
            }
            let _ = writeln!(
                html,
                "<div class=\"math-block\">{}</div>",
                render_latex_to_html(math_buf.trim())
            );
            continue;
        }

        // Markdown table
        if trimmed.starts_with('|') {
            let mut table_lines = Vec::new();
            while i < lines.len() && lines[i].trim().starts_with('|') {
                table_lines.push(lines[i].trim());
                i += 1;
            }
            render_markdown_table(&mut html, &table_lines, link_prefix);
            continue;
        }

        // Unordered list (supports indented nested `$$...$$` or sub-bullets)
        if trimmed.starts_with("- ") {
            let _ = writeln!(html, "<ul class=\"doc-list\">");
            while i < lines.len() {
                let cur = lines[i].trim();
                if let Some(item_start) = cur.strip_prefix("- ") {
                    let mut item_buf = item_start.to_string();
                    i += 1;
                    while i < lines.len() {
                        let next_raw = lines[i];
                        let next_t = next_raw.trim();
                        if next_t.is_empty()
                            || next_t.starts_with("- ")
                            || next_t.starts_with('#')
                            || next_t == "---"
                            || next_t.starts_with('|')
                        {
                            break;
                        }
                        if next_raw.starts_with("  ") || next_t.starts_with("$$") {
                            item_buf.push('\n');
                            item_buf.push_str(next_t);
                            i += 1;
                        } else {
                            break;
                        }
                    }
                    let _ = writeln!(
                        html,
                        "  <li>{}</li>",
                        format_markdown_block_inline(&item_buf, Some(link_prefix))
                    );
                } else {
                    break;
                }
            }
            let _ = writeln!(html, "</ul>");
            continue;
        }

        // Ordered list (`1. `, `2. `, ...)
        if is_ordered_list_item(trimmed) {
            let _ = writeln!(html, "<ol class=\"doc-list\">");
            while i < lines.len() {
                let cur = lines[i].trim();
                if let Some(item_text) = strip_ordered_list_prefix(cur) {
                    let _ = writeln!(
                        html,
                        "  <li>{}</li>",
                        format_markdown_inline_to_html(item_text, Some(link_prefix))
                    );
                    i += 1;
                } else {
                    break;
                }
            }
            let _ = writeln!(html, "</ol>");
            continue;
        }

        // Paragraph
        let mut para = Vec::new();
        while i < lines.len() {
            let cur = lines[i].trim();
            if cur.is_empty()
                || cur.starts_with('#')
                || cur == "---"
                || cur.starts_with('|')
                || cur.starts_with("- ")
                || cur.starts_with("$$")
                || is_ordered_list_item(cur)
            {
                break;
            }
            para.push(cur);
            i += 1;
        }
        if !para.is_empty() {
            let joined = para.join(" ");
            let _ = writeln!(
                html,
                "<p class=\"doc-p\">{}</p>",
                format_markdown_inline_to_html(&joined, Some(link_prefix))
            );
        }
    }

    html
}

fn render_markdown_table(html: &mut String, table_lines: &[&str], link_prefix: &str) {
    if table_lines.is_empty() {
        return;
    }
    let _ = writeln!(
        html,
        "<div class=\"table-wrap\"><table class=\"data-table\">"
    );
    for (idx, line) in table_lines.iter().enumerate() {
        let cells = split_markdown_table_cells(line);
        if idx == 1
            && cells
                .iter()
                .all(|c| !c.is_empty() && c.chars().all(|ch| ch == '-' || ch == ':'))
        {
            continue;
        }
        if idx == 0 {
            let _ = writeln!(html, "  <thead><tr>");
            for cell in &cells {
                let label = if cell == "SVG Trace" {
                    "Interactive Trace"
                } else {
                    cell.as_str()
                };
                let _ = writeln!(
                    html,
                    "    <th>{}</th>",
                    format_markdown_inline_to_html(label, Some(link_prefix))
                );
            }
            let _ = writeln!(html, "  </tr></thead><tbody>");
        } else {
            let _ = writeln!(html, "  <tr>");
            for cell in &cells {
                let _ = writeln!(
                    html,
                    "    <td>{}</td>",
                    format_markdown_inline_to_html(cell, Some(link_prefix))
                );
            }
            let _ = writeln!(html, "  </tr>");
        }
    }
    let _ = writeln!(html, "</tbody></table></div>");
}

fn is_ordered_list_item(s: &str) -> bool {
    strip_ordered_list_prefix(s).is_some()
}

fn strip_ordered_list_prefix(s: &str) -> Option<&str> {
    let dot_pos = s.find(". ")?;
    if dot_pos == 0 || dot_pos > 3 {
        return None;
    }
    if s[..dot_pos].chars().all(|c| c.is_ascii_digit()) {
        Some(s[dot_pos + 2..].trim())
    } else {
        None
    }
}

/// Formats multi-line Markdown text that may include embedded `$$...$$` display math lines.
pub fn format_markdown_block_inline(text: &str, link_prefix: Option<&str>) -> String {
    let mut out = String::new();
    let mut first = true;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("$$") && line.ends_with("$$") && line.len() >= 4 {
            let inner = &line[2..line.len() - 2];
            let _ = write!(
                out,
                "<div class=\"math-block\">{}</div>",
                render_latex_to_html(inner.trim())
            );
            first = false;
            continue;
        }
        if !first {
            out.push_str("<br/>");
        }
        out.push_str(&format_markdown_inline_to_html(line, link_prefix));
        first = false;
    }
    out
}

/// Converts inline Markdown (code spans, bold, italic, links, and inline LaTeX `$...$`)
/// into safe, self-contained HTML with zero external CDN dependencies.
pub fn format_markdown_inline_to_html(text: &str, link_prefix: Option<&str>) -> String {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let mut i = 0usize;
    let mut out = String::with_capacity(text.len() + 32);

    while i < len {
        // Inline code: `...`
        if chars[i] == '`'
            && let Some(end) = find_char(&chars, i + 1, '`')
        {
            let code: String = chars[i + 1..end].iter().collect();
            let _ = write!(out, "<code>{}</code>", escape_xml(&code));
            i = end + 1;
            continue;
        }

        // Display math inline: $$...$$
        if i + 1 < len
            && chars[i] == '$'
            && chars[i + 1] == '$'
            && let Some(end) = find_double(&chars, i + 2, '$')
        {
            let math: String = chars[i + 2..end].iter().collect();
            let _ = write!(
                out,
                "<div class=\"math-block\">{}</div>",
                render_latex_to_html(math.trim())
            );
            i = end + 2;
            continue;
        }

        // Inline math: $...$
        if chars[i] == '$'
            && let Some(end) = find_unescaped_dollar(&chars, i + 1)
        {
            let math: String = chars[i + 1..end].iter().collect();
            let _ = write!(
                out,
                "<span class=\"math\">{}</span>",
                render_latex_to_html(math.trim())
            );
            i = end + 1;
            continue;
        }

        // Bold: **...**
        if i + 1 < len
            && chars[i] == '*'
            && chars[i + 1] == '*'
            && let Some(end) = find_double(&chars, i + 2, '*')
        {
            let inner: String = chars[i + 2..end].iter().collect();
            let _ = write!(
                out,
                "<strong>{}</strong>",
                format_markdown_inline_to_html(&inner, link_prefix)
            );
            i = end + 2;
            continue;
        }

        // Italic: *...*
        if chars[i] == '*'
            && (i + 1 < len && chars[i + 1] != ' ' && chars[i + 1] != '*')
            && let Some(end) = find_char(&chars, i + 1, '*')
        {
            let inner: String = chars[i + 1..end].iter().collect();
            let _ = write!(
                out,
                "<em>{}</em>",
                format_markdown_inline_to_html(&inner, link_prefix)
            );
            i = end + 1;
            continue;
        }

        // Markdown link: [label](href)
        if chars[i] == '['
            && let Some(close_br) = find_char(&chars, i + 1, ']')
            && close_br + 1 < len
            && chars[close_br + 1] == '('
            && let Some(close_par) = find_char(&chars, close_br + 2, ')')
        {
            let label: String = chars[i + 1..close_br].iter().collect();
            let href: String = chars[close_br + 2..close_par].iter().collect();
            let (rewritten_label, rewritten_href) = rewrite_site_link(&label, &href, link_prefix);
            let _ = write!(
                out,
                "<a href=\"{}\">{}</a>",
                escape_xml(&rewritten_href),
                format_markdown_inline_to_html(&rewritten_label, None)
            );
            i = close_par + 1;
            continue;
        }

        push_escaped_char(&mut out, chars[i]);
        i += 1;
    }

    out
}

fn rewrite_site_link(label: &str, href: &str, link_prefix: Option<&str>) -> (String, String) {
    let Some(prefix) = link_prefix else {
        return (label.to_string(), href.to_string());
    };
    if let Some(pos) = href.find("witnesses_llm/")
        && href.ends_with(".json")
    {
        let file = &href[pos + "witnesses_llm/".len()..];
        return (label.to_string(), format!("{prefix}witnesses/{file}"));
    }
    if let Some(pos) = href.find("trajectories/")
        && href.ends_with(".svg")
    {
        let stem = href[pos + "trajectories/".len()..].trim_end_matches(".svg");
        let new_label = if label.eq_ignore_ascii_case("SVG") {
            "Trace".to_string()
        } else if label.eq_ignore_ascii_case("SVG Trace") {
            "Interactive Trace".to_string()
        } else {
            label.to_string()
        };
        return (new_label, format!("{prefix}traces/{stem}.html"));
    }
    if href == "summary.md" {
        return ("Suite Index".to_string(), format!("{prefix}index.html"));
    }
    if href == "trajectories/" {
        return ("Suite Index".to_string(), format!("{prefix}index.html"));
    }
    if href == "../witnesses_llm/" {
        return ("Suite Index".to_string(), format!("{prefix}index.html"));
    }
    (label.to_string(), href.to_string())
}

fn find_char(chars: &[char], start: usize, needle: char) -> Option<usize> {
    (start..chars.len()).find(|&idx| chars[idx] == needle)
}

fn find_double(chars: &[char], start: usize, needle: char) -> Option<usize> {
    (start..chars.len().saturating_sub(1))
        .find(|&idx| chars[idx] == needle && chars[idx + 1] == needle)
}

fn find_unescaped_dollar(chars: &[char], start: usize) -> Option<usize> {
    let mut j = start;
    while j < chars.len() {
        if chars[j] == '\\' {
            j += 2;
            continue;
        }
        if chars[j] == '$' {
            return Some(j);
        }
        j += 1;
    }
    None
}

fn push_escaped_char(out: &mut String, ch: char) {
    match ch {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        other => out.push(other),
    }
}

/// Converts a LaTeX math expression (without outer `$` / `$$`) into clean, offline
/// semantic HTML/Unicode math (supporting stacked fractions, superscripts/subscripts,
/// Greek letters, operators, and `\text{...}`).
pub fn render_latex_to_html(latex: &str) -> String {
    let chars: Vec<char> = latex.chars().collect();
    let mut pos = 0usize;
    parse_latex_seq(&chars, &mut pos, false)
}

fn parse_latex_seq(chars: &[char], pos: &mut usize, stop_at_brace: bool) -> String {
    let mut out = String::new();
    while *pos < chars.len() {
        let ch = chars[*pos];
        if stop_at_brace && ch == '}' {
            *pos += 1;
            break;
        }
        match ch {
            '{' => {
                *pos += 1;
                out.push_str(&parse_latex_seq(chars, pos, true));
            }
            '^' => {
                *pos += 1;
                let arg = parse_latex_arg(chars, pos);
                let _ = write!(out, "<sup>{arg}</sup>");
            }
            '_' => {
                *pos += 1;
                let arg = parse_latex_arg(chars, pos);
                let _ = write!(out, "<sub>{arg}</sub>");
            }
            '\\' => {
                *pos += 1;
                out.push_str(&parse_latex_command(chars, pos));
            }
            '-' => {
                *pos += 1;
                out.push('−');
            }
            other => {
                *pos += 1;
                push_escaped_char(&mut out, other);
            }
        }
    }
    out
}

fn parse_latex_arg(chars: &[char], pos: &mut usize) -> String {
    while *pos < chars.len() && chars[*pos].is_ascii_whitespace() {
        *pos += 1;
    }
    if *pos >= chars.len() {
        return String::new();
    }
    if chars[*pos] == '{' {
        *pos += 1;
        return parse_latex_seq(chars, pos, true);
    }
    if chars[*pos] == '\\' {
        *pos += 1;
        return parse_latex_command(chars, pos);
    }
    let ch = chars[*pos];
    *pos += 1;
    if ch == '-' {
        return "−".to_string();
    }
    let mut s = String::new();
    push_escaped_char(&mut s, ch);
    s
}

fn parse_latex_optional_bracket(chars: &[char], pos: &mut usize) -> Option<String> {
    let saved = *pos;
    while *pos < chars.len() && chars[*pos].is_ascii_whitespace() {
        *pos += 1;
    }
    if *pos >= chars.len() || chars[*pos] != '[' {
        *pos = saved;
        return None;
    }
    *pos += 1;
    let mut depth = 1usize;
    let mut raw = String::new();
    while *pos < chars.len() && depth > 0 {
        let c = chars[*pos];
        *pos += 1;
        if c == '[' {
            depth += 1;
            raw.push(c);
        } else if c == ']' {
            depth -= 1;
            if depth > 0 {
                raw.push(c);
            }
        } else {
            raw.push(c);
        }
    }
    Some(render_latex_to_html(raw.trim()))
}

fn parse_latex_raw_brace_text(chars: &[char], pos: &mut usize) -> String {
    while *pos < chars.len() && chars[*pos].is_ascii_whitespace() {
        *pos += 1;
    }
    if *pos < chars.len() && chars[*pos] == '{' {
        *pos += 1;
        let mut depth = 1usize;
        let mut raw = String::new();
        while *pos < chars.len() && depth > 0 {
            let c = chars[*pos];
            *pos += 1;
            if c == '{' {
                depth += 1;
                raw.push(c);
            } else if c == '}' {
                depth -= 1;
                if depth > 0 {
                    raw.push(c);
                }
            } else {
                raw.push(c);
            }
        }
        return raw;
    }
    String::new()
}

fn parse_latex_command(chars: &[char], pos: &mut usize) -> String {
    if *pos >= chars.len() {
        return String::new();
    }
    // Single non-alphabetic escaped symbol like `\{`, `\}`, `\,`, `\;`, `\ `
    if !chars[*pos].is_ascii_alphabetic() {
        let sym = chars[*pos];
        *pos += 1;
        return match sym {
            '{' => "{".to_string(),
            '}' => "}".to_string(),
            ',' => "&thinsp;".to_string(),
            ';' | ' ' => " ".to_string(),
            '|' => "‖".to_string(),
            _ => {
                let mut s = String::new();
                push_escaped_char(&mut s, sym);
                s
            }
        };
    }

    let start = *pos;
    while *pos < chars.len() && chars[*pos].is_ascii_alphabetic() {
        *pos += 1;
    }
    let cmd: String = chars[start..*pos].iter().collect();

    match cmd.as_str() {
        "frac" | "dfrac" | "tfrac" => {
            let num = parse_latex_arg(chars, pos);
            let den = parse_latex_arg(chars, pos);
            format!(
                "<span class=\"frac\"><span class=\"frac-num\">{num}</span><span class=\"frac-den\">{den}</span></span>"
            )
        }
        "text" | "mathrm" | "operatorname" => {
            let raw = parse_latex_raw_brace_text(chars, pos);
            let clean = raw.replace("\\_", "_");
            format!("<span class=\"math-text\">{}</span>", escape_xml(&clean))
        }
        "mathbf" | "boldsymbol" => {
            let inner = parse_latex_arg(chars, pos);
            format!("<strong>{inner}</strong>")
        }
        "mathbb" => {
            let raw = parse_latex_raw_brace_text(chars, pos);
            match raw.trim() {
                "E" => "𝔼".to_string(),
                "Z" => "ℤ".to_string(),
                "R" => "ℝ".to_string(),
                "N" => "ℕ".to_string(),
                "Q" => "ℚ".to_string(),
                other => escape_xml(other),
            }
        }
        "left" | "right" | "big" | "bigl" | "bigr" | "Big" | "Bigl" | "Bigr" | "bigg" | "biggl"
        | "biggr" | "Bigg" | "Biggl" | "Biggr" => {
            // Consume delimiter token immediately following sizing command.
            while *pos < chars.len() && chars[*pos].is_ascii_whitespace() {
                *pos += 1;
            }
            if *pos >= chars.len() {
                return String::new();
            }
            if chars[*pos] == '.' {
                *pos += 1;
                return String::new();
            }
            if chars[*pos] == '\\' {
                *pos += 1;
                return parse_latex_command(chars, pos);
            }
            let ch = chars[*pos];
            *pos += 1;
            let mut s = String::new();
            push_escaped_char(&mut s, ch);
            s
        }
        "xrightarrow" | "xleftarrow" => {
            let below = parse_latex_optional_bracket(chars, pos);
            let above = parse_latex_arg(chars, pos);
            let dir_cls = if cmd == "xrightarrow" {
                "xarrow-right"
            } else {
                "xarrow-left"
            };
            let aria = if cmd == "xrightarrow" { "→" } else { "←" };
            let mut html = format!(
                "<span class=\"xarrow\"><span class=\"xarrow-top\">{above}</span><span class=\"xarrow-line {dir_cls}\" aria-label=\"{aria}\"></span>"
            );
            if let Some(bot) = below
                && !bot.is_empty()
            {
                let _ = write!(html, "<span class=\"xarrow-bot\">{bot}</span>");
            }
            html.push_str("</span>");
            html
        }
        "not" => {
            while *pos < chars.len() && chars[*pos].is_ascii_whitespace() {
                *pos += 1;
            }
            if *pos < chars.len() && chars[*pos] == '\\' {
                *pos += 1;
                let next_start = *pos;
                while *pos < chars.len() && chars[*pos].is_ascii_alphabetic() {
                    *pos += 1;
                }
                let next_cmd: String = chars[next_start..*pos].iter().collect();
                match next_cmd.as_str() {
                    "subseteq" => "⊈".to_string(),
                    "in" => "∉".to_string(),
                    "subset" => "⊄".to_string(),
                    _ => format!("¬{next_cmd}"),
                }
            } else {
                "¬".to_string()
            }
        }
        // Greek letters
        "rho" => "ρ".to_string(),
        "Delta" => "Δ".to_string(),
        "delta" => "δ".to_string(),
        "alpha" => "α".to_string(),
        "beta" => "β".to_string(),
        "gamma" => "γ".to_string(),
        "Gamma" => "Γ".to_string(),
        "sigma" => "σ".to_string(),
        "Sigma" => "Σ".to_string(),
        "pi" => "π".to_string(),
        "Pi" => "Π".to_string(),
        "epsilon" | "varepsilon" => "ε".to_string(),
        "theta" | "vartheta" => "θ".to_string(),
        "Theta" => "Θ".to_string(),
        "lambda" => "λ".to_string(),
        "Lambda" => "Λ".to_string(),
        "mu" => "μ".to_string(),
        "nu" => "ν".to_string(),
        "xi" => "ξ".to_string(),
        "Xi" => "Ξ".to_string(),
        "eta" => "η".to_string(),
        "tau" => "τ".to_string(),
        "kappa" => "κ".to_string(),
        "zeta" => "ζ".to_string(),
        "chi" => "χ".to_string(),
        "phi" | "varphi" => "φ".to_string(),
        "Phi" => "Φ".to_string(),
        "psi" => "ψ".to_string(),
        "Psi" => "Ψ".to_string(),
        "omega" => "ω".to_string(),
        "Omega" => "Ω".to_string(),
        // Arrows & relations
        "to" | "rightarrow" => " → ".to_string(),
        "leftarrow" => " ← ".to_string(),
        "leftrightarrow" => " ↔ ".to_string(),
        "iff" | "Longleftrightarrow" => " ⇔ ".to_string(),
        "implies" | "Rightarrow" => " ⇒ ".to_string(),
        "le" | "leq" => " ≤ ".to_string(),
        "ge" | "geq" => " ≥ ".to_string(),
        "ne" | "neq" => " ≠ ".to_string(),
        "approx" => " ≈ ".to_string(),
        "sim" => " ∼ ".to_string(),
        "equiv" => " ≡ ".to_string(),
        "ll" => " ≪ ".to_string(),
        "gg" => " ≫ ".to_string(),
        "lesssim" => " ≲ ".to_string(),
        "gtrsim" => " ≳ ".to_string(),
        "propto" => " ∝ ".to_string(),
        // Operators & sets
        "infty" => "∞".to_string(),
        "cdot" => " · ".to_string(),
        "times" => " × ".to_string(),
        "pm" => " ± ".to_string(),
        "in" => " ∈ ".to_string(),
        "notin" => " ∉ ".to_string(),
        "subseteq" => " ⊆ ".to_string(),
        "subset" => " ⊂ ".to_string(),
        "cup" => " ∪ ".to_string(),
        "cap" => " ∩ ".to_string(),
        "setminus" => " ∖ ".to_string(),
        "emptyset" => "∅".to_string(),
        "mid" => " | ".to_string(),
        "sum" => "∑".to_string(),
        "prod" => "∏".to_string(),
        "lfloor" => "⌊".to_string(),
        "rfloor" => "⌋".to_string(),
        "lceil" => "⌈".to_string(),
        "rceil" => "⌉".to_string(),
        "dots" | "ldots" | "cdots" => "…".to_string(),
        "quad" => "&emsp;".to_string(),
        "qquad" => "&emsp;&emsp;".to_string(),
        "bmod" => " <span class=\"math-text\">mod</span> ".to_string(),
        "pmod" => {
            let arg = parse_latex_arg(chars, pos);
            format!(" (<span class=\"math-text\">mod</span> {arg})")
        }
        "ln" => "<span class=\"math-text\">ln</span> ".to_string(),
        "log" => "<span class=\"math-text\">log</span> ".to_string(),
        "min" => "<span class=\"math-text\">min</span> ".to_string(),
        "max" => "<span class=\"math-text\">max</span> ".to_string(),
        "sup" => "<span class=\"math-text\">sup</span> ".to_string(),
        "inf" => "<span class=\"math-text\">inf</span> ".to_string(),
        "arg" => "<span class=\"math-text\">arg</span>".to_string(),
        "argmin" => "<span class=\"math-text\">argmin</span> ".to_string(),
        "diam" => "<span class=\"math-text\">diam</span>".to_string(),
        other => escape_xml(other),
    }
}
