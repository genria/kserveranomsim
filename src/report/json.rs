//! Reproducible JSON witness and near-miss serialization / loading.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::algo::{InitMode, format_big_rational, format_ratio_opt};
use crate::metric::VertexId;
use crate::search::{NearMiss, Witness};

/// Serializable near-miss record stored in `witnesses/near_misses.json` for Tier 3 inspection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NearMissRecord {
    pub algorithm: String,
    pub metric_family: String,
    pub metric_label: String,
    pub k: usize,
    pub init_mode: InitMode,
    pub initial_k: Vec<VertexId>,
    pub initial_k1: Vec<VertexId>,
    pub sequence: Vec<VertexId>,
    pub cost_k: String,
    pub cost_k1: String,
    pub ratio: String,
    pub seed: u64,
}

impl NearMissRecord {
    /// Converts a runtime `NearMiss` into a serializable record.
    pub fn from_near_miss(metric_family: &str, nm: &NearMiss, seed: u64) -> Self {
        Self {
            algorithm: nm.algorithm.as_str().to_string(),
            metric_family: metric_family.to_string(),
            metric_label: nm.metric_label.clone(),
            k: nm.k,
            init_mode: nm.init_mode,
            initial_k: nm.initial_k.clone(),
            initial_k1: nm.initial_k1.clone(),
            sequence: nm.sequence.clone(),
            cost_k: format_big_rational(&nm.eval.cost_k),
            cost_k1: format_big_rational(&nm.eval.cost_k1),
            ratio: format_ratio_opt(&nm.eval.ratio),
            seed,
        }
    }
}

/// Writes a single canonical JSON witness to `<dir>/<witness.id>.json`.
pub fn write_witness(dir: &Path, witness: &Witness) -> Result<PathBuf, String> {
    fs::create_dir_all(dir)
        .map_err(|e| format!("failed to create witness dir '{}': {e}", dir.display()))?;
    let path = dir.join(format!("{}.json", witness.id));
    let json = serde_json::to_string_pretty(witness)
        .map_err(|e| format!("failed to serialize witness '{}': {e}", witness.id))?;
    fs::write(&path, format!("{json}\n"))
        .map_err(|e| format!("failed to write '{}': {e}", path.display()))?;
    Ok(path)
}

/// Loads all witness JSON files from `dir` (skipping `near_misses.json`), sorted deterministically.
pub fn load_witnesses(dir: &Path) -> Result<Vec<Witness>, String> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut paths = Vec::new();
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("failed to read witness dir '{}': {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("failed to read dir entry: {e}"))?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        if path.file_name().and_then(|s| s.to_str()) == Some("near_misses.json") {
            continue;
        }
        paths.push(path);
    }
    paths.sort();

    let mut witnesses = Vec::with_capacity(paths.len());
    for path in paths {
        let content = fs::read_to_string(&path)
            .map_err(|e| format!("failed to read '{}': {e}", path.display()))?;
        let witness: Witness = serde_json::from_str(&content)
            .map_err(|e| format!("failed to parse witness '{}': {e}", path.display()))?;
        witnesses.push(witness);
    }
    witnesses.sort_by(|a, b| {
        a.algorithm
            .cmp(&b.algorithm)
            .then_with(|| a.metric.kind.cmp(&b.metric.kind))
            .then_with(|| a.k.cmp(&b.k))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(witnesses)
}

/// Writes Tier 3 near-miss records to `<dir>/near_misses.json`.
pub fn write_near_misses(dir: &Path, records: &[NearMissRecord]) -> Result<PathBuf, String> {
    fs::create_dir_all(dir)
        .map_err(|e| format!("failed to create witness dir '{}': {e}", dir.display()))?;
    let path = dir.join("near_misses.json");
    let json = serde_json::to_string_pretty(records)
        .map_err(|e| format!("failed to serialize near misses: {e}"))?;
    fs::write(&path, format!("{json}\n"))
        .map_err(|e| format!("failed to write '{}': {e}", path.display()))?;
    Ok(path)
}

/// Loads Tier 3 near-miss records from `<dir>/near_misses.json` if present.
pub fn load_near_misses(dir: &Path) -> Result<Vec<NearMissRecord>, String> {
    let path = dir.join("near_misses.json");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let content = fs::read_to_string(&path)
        .map_err(|e| format!("failed to read '{}': {e}", path.display()))?;
    serde_json::from_str(&content).map_err(|e| format!("failed to parse '{}': {e}", path.display()))
}
