use crate::config::Config;
use crate::domain::AuditRecord;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

const MAX_AUDIT_BYTES: u64 = 2 * 1024 * 1024; // 2 MiB 封顶
const KEEP_AUDIT_LINES: usize = 1000;

pub fn append_audit(record: &AuditRecord) -> Result<(), String> {
    append_audit_to(&Config::audit_log_path(), record)
}

pub fn append_audit_with(record: &AuditRecord, path: Option<&Path>) -> Result<(), String> {
    match path {
        Some(p) => append_audit_to(p, record),
        None => append_audit(record),
    }
}

pub fn append_audit_to(path: &Path, record: &AuditRecord) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建审计日志目录失败: {e}"))?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("打开审计日志失败: {e}"))?;
    let line = serde_json::to_string(record).map_err(|e| format!("序列化审计记录失败: {e}"))?;
    writeln!(file, "{line}").map_err(|e| format!("写入审计日志失败: {e}"))?;
    drop(file);

    let _ = rotate_jsonl_if_needed(path, MAX_AUDIT_BYTES, KEEP_AUDIT_LINES);
    Ok(())
}

/// 当 JSONL 审计日志超过体积上限时，原子截断并保留最新 `keep_lines` 行，避免无限增长
pub fn rotate_jsonl_if_needed(path: &Path, max_bytes: u64, keep_lines: usize) -> Result<bool, String> {
    let Ok(meta) = fs::metadata(path) else {
        return Ok(false);
    };
    if meta.len() <= max_bytes {
        return Ok(false);
    }
    let raw = fs::read_to_string(path).map_err(|e| format!("读取待轮转日志失败: {e}"))?;
    let lines: Vec<&str> = raw.lines().collect();
    let start = lines.len().saturating_sub(keep_lines);
    let mut trimmed = lines[start..].join("\n");
    if !trimmed.is_empty() {
        trimmed.push('\n');
    }
    let tmp = path.with_extension(format!("jsonl.{}.tmp", std::process::id()));
    let result = (|| {
        fs::write(&tmp, trimmed).map_err(|e| format!("写入临时轮转日志失败: {e}"))?;
        fs::rename(&tmp, path).map_err(|e| format!("替换轮转日志失败: {e}"))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map(|_| true)
}

/// 就地截断纯文本日志（如 `guard.log`），保留相同 inode 以便 `launchd`/`systemd` 重定向句柄持续写入
pub fn truncate_text_log_if_large(path: &Path, max_bytes: u64, keep_tail_bytes: usize) {
    let Ok(meta) = fs::metadata(path) else {
        return;
    };
    if meta.len() <= max_bytes {
        return;
    }
    let Ok(bytes) = fs::read(path) else {
        return;
    };
    let tail_start = bytes.len().saturating_sub(keep_tail_bytes);
    // 对齐到完整行首，避免半行乱码
    let aligned = bytes[tail_start..]
        .iter()
        .position(|&b| b == b'\n')
        .map(|pos| tail_start + pos + 1)
        .unwrap_or(tail_start);
    let tail = &bytes[aligned.min(bytes.len())..];

    if let Ok(mut f) = OpenOptions::new().write(true).truncate(true).open(path) {
        let _ = f.write_all(tail);
    }
}

pub fn read_recent_audit(limit: usize) -> Vec<AuditRecord> {
    read_recent_audit_from(&Config::audit_log_path(), limit)
}

pub fn read_recent_audit_from(path: &Path, limit: usize) -> Vec<AuditRecord> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut records: Vec<AuditRecord> = raw
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<AuditRecord>(line).ok())
        .take(limit)
        .collect();
    records.reverse();
    records
}
