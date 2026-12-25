use crate::config::Config;
use crate::platform::normalize_for_match;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// 轻量化虚拟环境活跃度账本：记录每个环境“最后一次被检测到真实运行”的时间，
/// 弥补 macOS 默认不实时更新文件访问时间 (atime) 的短板。
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct ActivityLedger {
    pub seen_at: HashMap<PathBuf, DateTime<Utc>>,
    #[serde(skip)]
    dirty: bool,
    #[serde(skip)]
    last_flush: Option<Instant>,
}

impl ActivityLedger {
    pub fn load() -> Self {
        let path = Config::activity_ledger_path();
        if let Ok(raw) = fs::read_to_string(&path)
            && let Ok(mut parsed) = serde_json::from_str::<ActivityLedger>(&raw)
        {
            parsed.dirty = false;
            parsed.last_flush = Some(Instant::now());
            return parsed;
        }
        Self::default()
    }

    pub fn last_seen(&self, env_path: &Path) -> Option<DateTime<Utc>> {
        let norm = normalize_for_match(env_path);
        self.seen_at.get(&norm).copied()
    }

    pub fn record_seen(&mut self, env_path: &Path, now: DateTime<Utc>) {
        let norm = normalize_for_match(env_path);
        let should_update = self
            .seen_at
            .get(&norm)
            .is_none_or(|prev| (now - *prev).num_minutes() >= 10);
        if should_update {
            self.seen_at.insert(norm, now);
            self.dirty = true;
        }
    }

    /// 节流写盘：仅当有变化且距上次落盘超过 10 分钟（或强制刷新）才写磁盘
    pub fn flush_if_needed(&mut self, force: bool) {
        if !self.dirty {
            return;
        }
        let elapsed_ok = self
            .last_flush
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(600));
        if !force && !elapsed_ok {
            return;
        }
        let path = Config::activity_ledger_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self)
            && crate::config::write_atomic(&path, json.as_bytes()).is_ok()
        {
            self.dirty = false;
            self.last_flush = Some(Instant::now());
        }
    }
}
