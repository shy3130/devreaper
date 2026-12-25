//! Attribute only a paired command's measured increase. Never use the live
//! size of an existing directory (or an unrelated change under /tmp) as growth.
use super::ledger::{PreToolSnapshot, SessionLedger, SessionStore, collapse_to_tmp_top_entry};
use super::parser::ParsedCommand;
use crate::config::Config;
use crate::platform::normalize_for_match;
use crate::scanner::size::measure_growth_bytes;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MEASURE_BUDGET: Duration = Duration::from_millis(450);

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Baseline {
    pub project: PathBuf,
    pub path: PathBuf,
    pub bytes: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Growth {
    pub project: PathBuf,
    pub path: PathBuf,
    pub added_bytes: u64,
    pub samples: u64,
    pub skipped: u64,
    pub finished_at: DateTime<Utc>,
}

fn project_for(ledger: &SessionLedger, path: &Path) -> Option<PathBuf> {
    let path = normalize_for_match(path);
    let matching = ledger
        .workspace_paths
        .iter()
        .filter(|root| path.starts_with(normalize_for_match(root)))
        .max_by_key(|root| root.components().count());
    matching
        .or_else(|| {
            ledger
                .cwd
                .as_ref()
                .filter(|cwd| path.starts_with(normalize_for_match(cwd)))
        })
        .or_else(|| (ledger.workspace_paths.len() == 1).then(|| &ledger.workspace_paths[0]))
        .cloned()
}

pub(super) fn capture(
    ledger: &SessionLedger,
    parsed: &ParsedCommand,
    config: &Config,
) -> Vec<Baseline> {
    let mut targets = BTreeMap::<PathBuf, Option<PathBuf>>::new();
    let mut add = |path: &Path, origin: &Path| {
        let path = normalize_for_match(path);
        let project = project_for(ledger, origin);
        if project.is_none()
            || !path.is_absolute()
            || super::hook::is_devreaper_internal_path(&path)
        {
            return;
        }
        targets
            .entry(path)
            .and_modify(|previous| {
                if *previous != project {
                    *previous = None;
                }
            })
            .or_insert(project);
    };
    for env in &parsed.used_envs {
        add(&env.path, &env.path);
    }
    for intent in &parsed.venv_creations {
        if let Some(dest) = &intent.target_path {
            add(dest, &intent.project_dir);
        }
    }
    for (raw, origin) in &parsed.temp_origins {
        if let Some((path, _)) = collapse_to_tmp_top_entry(raw, config) {
            // Never size a whole workspace or the test/agent home as a temp file.
            if !ledger
                .workspace_paths
                .iter()
                .chain(ledger.cwd.iter())
                .any(|ws| normalize_for_match(ws).starts_with(&path))
            {
                add(&path, origin);
            }
        }
    }
    let deadline = Instant::now() + MEASURE_BUDGET;
    let mut out: Vec<Baseline> = Vec::new();
    for (path, project) in targets {
        let Some(project) = project else { continue };
        if out.iter().any(|base| path.starts_with(&base.path)) {
            continue;
        }
        out.push(Baseline {
            bytes: measure_growth_bytes(&path, deadline),
            project,
            path,
        });
    }
    out
}

fn overlaps(other: &SessionLedger, path: &Path, start: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    let intersects = |p: &Path| path.starts_with(p) || p.starts_with(path);
    other.pending_snapshots.values().any(|snap| {
        now - snap.captured_at < chrono::Duration::minutes(10)
            && snap.before.iter().any(|b| intersects(&b.path))
    }) || other
        .growth
        .iter()
        .any(|g| g.finished_at >= start && intersects(&g.path))
}

pub(super) fn finish(ledger: &mut SessionLedger, store: &SessionStore, snap: &PreToolSnapshot) {
    if snap.before.is_empty() {
        return;
    }
    // Events hold the hook lock, commands never do. The first finisher sees
    // the other pending call. The last sees its completion timestamp.
    let others: Vec<_> = store
        .list_recent(50, Duration::from_millis(10))
        .into_iter()
        .filter(|s| s.conversation_id != ledger.conversation_id)
        .collect();
    let now = Utc::now();
    // 顺手清理已不存在且陈旧的 temps/envs（不误删仍存在的）
    ledger.temps.retain(|t| {
        t.exists || now - t.last_seen_at < chrono::Duration::days(7) || t.path.exists()
    });
    ledger.envs.retain(|e| {
        e.exists || now - e.last_used_at < chrono::Duration::days(7) || e.path.exists()
    });
    let deadline = Instant::now() + MEASURE_BUDGET;
    for b in &snap.before {
        let path = &b.path;
        let env = ledger
            .envs
            .iter()
            .find(|e| normalize_for_match(&e.path) == *path);
        let temp = ledger
            .temps
            .iter()
            .find(|t| normalize_for_match(&t.path) == *path);
        if env.is_none() && temp.is_none() {
            continue;
        }
        let after = measure_growth_bytes(path, deadline);
        let conflict = now - snap.captured_at >= chrono::Duration::minutes(10)
            || overlaps(ledger, path, snap.captured_at, now)
            || others
                .iter()
                .any(|s| overlaps(s, path, snap.captured_at, now));
        let delta = b
            .bytes
            .zip(after)
            .filter(|_| !conflict)
            .map(|(before, after)| after.saturating_sub(before));
        let i = ledger
            .growth
            .iter()
            .position(|g| g.project == b.project && g.path == *path)
            .unwrap_or_else(|| {
                ledger.growth.push(Growth {
                    project: b.project.clone(),
                    path: path.clone(),
                    added_bytes: 0,
                    samples: 0,
                    skipped: 0,
                    finished_at: now,
                });
                ledger.growth.len() - 1
            });
        let record = &mut ledger.growth[i];
        record.finished_at = now;
        if let Some(added) = delta {
            record.samples += 1;
            record.added_bytes = record.added_bytes.saturating_add(added);
        } else {
            record.skipped += 1;
        }
    }
    // growth 历史有界：保留近 24 小时且最多 200 条（超出时丢弃最旧的）
    let retention_cutoff = now - chrono::Duration::hours(24);
    ledger.growth.retain(|g| g.finished_at >= retention_cutoff);
    if ledger.growth.len() > 200 {
        ledger.growth.sort_by_key(|g| g.finished_at);
        let drop = ledger.growth.len() - 200;
        ledger.growth.drain(..drop);
    }
}
