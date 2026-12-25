use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// 界面与输出语言："auto"（跟随系统）| "zh" | "en"
    pub language: String,
    /// Web 控制台外观主题："auto"（跟随系统）| "light" | "dark"
    pub theme: String,
    pub scan: ScanConfig,
    pub tmp: TmpConfig,
    pub quarantine: QuarantineConfig,
    pub guard: GuardConfig,
    pub session: SessionConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionConfig {
    /// 是否启用 Agent 会话级项目环境与临时文件实时提示
    pub enabled: bool,
    /// 让 Agent 在规划前台长任务时主动选择托管。普通命令仍由客户端直接执行。
    pub auto_manage_tasks: bool,
    /// 允许智能归档和明确声明的临时文件回收。关闭后保留整个任务目录。
    pub auto_archive_tasks: bool,
    /// 本会话临时文件体积再增长超过此值 (MiB) 时，发出一次增量轻提示
    pub temp_delta_hint_mb: u64,
    /// 单会话临时文件总计超过此值 (GiB) 时，同时提醒模型执行先归档再清理
    pub session_tmp_warn_gb: f64,
    /// 项目已有虚拟环境时，Agent 尝试重复新建虚拟环境是否弹出确认 (`ask`)
    pub guard_duplicate_venv: bool,
    /// 会话账本保留天数（超时自动清理）
    pub retention_days: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct QuarantineConfig {
    /// 延迟隔离仓保留小时数（到期自动物理释放，期间随时一键原路还原）
    pub retention_hours: u64,
    /// 急救穿透红线（整盘可用低于此值时，优先释放隔离仓旧批次保底不爆盘）
    pub emergency_free_gb: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanConfig {
    pub project_roots: Vec<String>,
    /// 自动扫描用户主目录 ~ 下的常见工作区（安全跳过 Library/.Trash/.cache 等），防止漏掉主目录中任意项目里的虚拟环境
    pub scan_home_wide: bool,
    pub max_depth: usize,
    pub include_node_modules: bool,
    /// 扫描带同级清单文件的重型可重建项目构建/依赖目录（Rust target、Maven/Gradle、.next/.nuxt、Pods、PHP vendor、Ruby bundle）
    pub include_build_artifacts: bool,
    pub active_days: u64,
    pub stale_days: u64,
    /// 待清理（孤儿/闲置）虚拟环境软预警个数上限
    pub max_cleanable_envs: usize,
    /// 全机虚拟环境总数软预警上限（防 AI 反复新建重复环境）
    pub max_total_envs: usize,
    /// 用户主动加入保护白名单的虚拟环境路径（按 `i` 一键添加/取消，受安全锁强制保护）
    pub protected_env_paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TmpConfig {
    pub watch_private_tmp: bool,
    pub watch_user_tmpdir: bool,
    pub keep_latest_per_group: usize,
    pub min_idle_minutes: u64,
    pub max_keep_age_hours: u64,
    pub protected_patterns: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GuardConfig {
    pub interval_seconds: u64,
    pub tmp_max_gb: f64,
    pub low_disk_alert_gb: f64,
    pub notify_cooldown_minutes: u64,
    pub auto_reap_mode: String, // "permanent" | "trash"
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: "auto".to_string(),
            theme: "auto".to_string(),
            scan: ScanConfig::default(),
            tmp: TmpConfig::default(),
            quarantine: QuarantineConfig::default(),
            guard: GuardConfig::default(),
            session: SessionConfig::default(),
        }
    }
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_manage_tasks: true,
            auto_archive_tasks: true,
            temp_delta_hint_mb: 50,
            session_tmp_warn_gb: 1.0,
            guard_duplicate_venv: true,
            retention_days: 7,
        }
    }
}

impl SessionConfig {
    pub fn automatic_tasks_enabled(&self) -> bool {
        self.enabled && self.auto_manage_tasks
    }
}

impl Default for QuarantineConfig {
    fn default() -> Self {
        Self {
            retention_hours: 24,
            emergency_free_gb: 15.0,
        }
    }
}

impl Default for ScanConfig {
    fn default() -> Self {
        Self {
            // 默认为空：配合 scan_home_wide=true 自动发现用户主目录下所有工作区；
            // 如需额外扫描外接 SSD 或非主目录路径（如 /Volumes/WorkSSD/code），在此追加即可
            project_roots: Vec::new(),
            scan_home_wide: true,
            max_depth: 5,
            include_node_modules: true,
            include_build_artifacts: true,
            active_days: 30,
            stale_days: 60,
            max_cleanable_envs: 5,
            max_total_envs: 30,
            protected_env_paths: Vec::new(),
        }
    }
}

pub const BUILTIN_TMP_PROTECTED_PATTERNS: &[&str] = &[
    "com.apple.*",
    "com.openai.*",
    "codex-*",
    "claude-*",
    "dsh-*",
    "TemporaryItems",
    "Library",
    "powerlog*",
    "FTABHarvest",
    "OSL_PIPE_*",
    "systemd-private-*",
    "snap-private-tmp",
    "ssh-*",
    "tmux-*",
    "pulse-*",
    ".*",
];

pub fn is_builtin_tmp_pattern(pattern: &str) -> bool {
    BUILTIN_TMP_PROTECTED_PATTERNS.contains(&pattern)
}

impl Default for TmpConfig {
    fn default() -> Self {
        Self {
            watch_private_tmp: true,
            watch_user_tmpdir: true,
            keep_latest_per_group: 3,
            min_idle_minutes: 30,
            max_keep_age_hours: 24,
            protected_patterns: vec![
                "com.apple.*".into(),
                "com.openai.*".into(),
                "codex-*".into(),
                "claude-*".into(),
                "TemporaryItems".into(),
                "Library".into(),
                "powerlog*".into(),
                "FTABHarvest".into(),
                "OSL_PIPE_*".into(),
                "systemd-private-*".into(),
                "snap-private-tmp".into(),
                "ssh-*".into(),
                "tmux-*".into(),
                "pulse-*".into(),
                ".*".into(),
            ],
        }
    }
}

impl Default for GuardConfig {
    fn default() -> Self {
        Self {
            interval_seconds: 120,
            tmp_max_gb: 20.0,
            low_disk_alert_gb: 30.0,
            notify_cooldown_minutes: 30,
            auto_reap_mode: "quarantine".to_string(),
        }
    }
}

impl Config {
    pub fn config_path() -> PathBuf {
        home_dir().join(".config").join("devreaper").join("config.toml")
    }

    pub fn data_dir() -> PathBuf {
        home_dir().join(".local").join("share").join("devreaper")
    }

    pub fn audit_log_path() -> PathBuf {
        Self::data_dir().join("audit.jsonl")
    }

    pub fn activity_ledger_path() -> PathBuf {
        Self::data_dir().join("activity.json")
    }

    pub fn backups_dir() -> PathBuf {
        Self::data_dir().join("backups")
    }

    pub fn quarantine_dir() -> PathBuf {
        Self::data_dir().join("quarantine")
    }

    pub fn archives_dir() -> PathBuf {
        Self::data_dir().join("archives")
    }

    pub fn guard_log_path() -> PathBuf {
        Self::data_dir().join("guard.log")
    }

    pub fn sessions_dir() -> PathBuf {
        Self::data_dir().join("sessions")
    }

    pub fn load() -> Self {
        Self::read_checked().unwrap_or_default()
    }

    pub fn read_checked() -> Result<Self, String> {
        read_checked_from(&Self::config_path())
    }

    fn read_config() -> Option<Self> {
        Self::read_checked().ok()
    }

    /// A failed or partial settings read must not authorize a move at job completion.
    pub(crate) fn load_for_task() -> Self {
        Self::read_config().unwrap_or_else(|| {
            let mut config = Self::default();
            config.session.auto_archive_tasks = false;
            config.session.auto_manage_tasks = false;
            config
        })
    }

    pub fn save_default_if_missing() -> Result<PathBuf, String> {
        let path = Self::config_path();
        if path.exists() {
            return Ok(path);
        }
        Self::default().save()?;
        Ok(path)
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("无法创建配置目录: {e}"))?;
        }
        let body = toml::to_string_pretty(self).map_err(|e| format!("配置序列化失败: {e}"))?;
        write_atomic(&path, body.as_bytes()).map_err(|e| format!("写入配置失败: {e}"))
    }

    pub fn resolved_project_roots(&self) -> Vec<PathBuf> {
        self.scan
            .project_roots
            .iter()
            .map(|p| expand_tilde(p))
            .filter(|p| p.exists())
            .collect()
    }

    pub fn is_tmp_protected_name(&self, name: &str) -> bool {
        self.matching_tmp_protected_pattern(name).is_some()
    }

    pub fn matching_tmp_protected_pattern(&self, name: &str) -> Option<&str> {
        self.tmp
            .protected_patterns
            .iter()
            .find(|pat| glob_match(pat, name))
            .map(String::as_str)
    }

    /// 仅当临时条目命中用户自定义白名单（且未命中系统内置保护规则）时返回匹配的规则字符串
    pub fn matching_user_tmp_pattern(&self, name: &str) -> Option<&str> {
        if self
            .tmp
            .protected_patterns
            .iter()
            .any(|pat| is_builtin_tmp_pattern(pat) && glob_match(pat, name))
        {
            return None;
        }
        self.tmp
            .protected_patterns
            .iter()
            .find(|pat| !is_builtin_tmp_pattern(pat) && glob_match(pat, name))
            .map(String::as_str)
    }

    pub fn is_protected_env(&self, path: &Path) -> bool {
        let raw_input = path.to_string_lossy();
        let expanded_input = expand_tilde(raw_input.trim());
        let target = fs::canonicalize(&expanded_input).unwrap_or(expanded_input);
        self.scan.protected_env_paths.iter().any(|raw| {
            let expanded = expand_tilde(raw);
            let canon = fs::canonicalize(&expanded).unwrap_or(expanded);
            target == canon || target.starts_with(&canon)
        })
    }

    /// 切换虚拟环境路径的保护白名单状态：返回 `true` 表示已加入保护，`false` 表示已移出
    pub fn toggle_protected_env(&mut self, path: &Path) -> bool {
        let raw_input = path.to_string_lossy();
        let trimmed = raw_input.trim();
        let expanded_input = expand_tilde(trimmed);
        let target = fs::canonicalize(&expanded_input).unwrap_or(expanded_input);
        if let Some(pos) = self.scan.protected_env_paths.iter().position(|raw| {
            if raw.trim() == trimmed {
                return true;
            }
            let expanded = expand_tilde(raw);
            let canon = fs::canonicalize(&expanded).unwrap_or(expanded);
            target == canon
        }) {
            self.scan.protected_env_paths.remove(pos);
            false
        } else {
            self.scan.protected_env_paths.push(shorten_home(&target));
            true
        }
    }

    /// 切换临时目录名称模式（如 `foo*`）的白名单状态：返回 `true` 表示已加入保护，`false` 表示已移出
    pub fn toggle_protected_tmp_pattern(&mut self, pattern: &str) -> bool {
        let pat = pattern.trim();
        if let Some(pos) = self
            .tmp
            .protected_patterns
            .iter()
            .position(|p| p == pat)
        {
            self.tmp.protected_patterns.remove(pos);
            false
        } else {
            self.tmp.protected_patterns.push(pat.to_string());
            true
        }
    }

    /// 添加额外项目扫描目录（如外接 SSD 挂载点或自定义工作区）；返回 `(保存路径, 是否新添加)`
    pub fn add_project_root(&mut self, raw: &str) -> Result<(String, bool), String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(crate::i18n::tr(
                "请输入目录路径（支持 ~ 开头，如 /Volumes/WorkSSD/code）",
                "Please enter a directory path (supports ~, e.g. /Volumes/WorkSSD/code)",
            )
            .to_string());
        }
        let expanded = expand_tilde(trimmed);
        if !expanded.is_absolute() {
            return Err(crate::i18n::tr(
                "请输入绝对路径（如 /Volumes/WorkSSD/code 或 ~/Workspace）",
                "Please enter an absolute path (e.g. /Volumes/WorkSSD/code or ~/Workspace)",
            )
            .to_string());
        }
        if !expanded.exists() {
            return Err(crate::i18n::tr(
                "目录不存在，请检查路径或确认外接盘已挂载",
                "Directory does not exist; check the path or ensure the drive is mounted",
            )
            .to_string());
        }
        if !expanded.is_dir() {
            return Err(crate::i18n::tr(
                "目标不是目录，请选择文件夹路径",
                "Target is not a directory; please provide a folder path",
            )
            .to_string());
        }
        let canon = fs::canonicalize(&expanded).unwrap_or(expanded);
        if is_forbidden_scan_root(&canon) {
            return Err(crate::i18n::tr(
                "出于安全与性能保护，不允许添加系统根目录或 /Volumes 总目录；请选择具体外接盘或工作区子目录",
                "System roots and bare /Volumes are blocked for safety and performance; choose a specific volume or workspace subfolder",
            )
            .to_string());
        }
        if let Some(existing) = self.scan.project_roots.iter().find(|entry| {
            if entry.trim() == trimmed {
                return true;
            }
            let e_exp = expand_tilde(entry);
            let e_canon = fs::canonicalize(&e_exp).unwrap_or(e_exp);
            e_canon == canon
        }) {
            return Ok((existing.clone(), false));
        }
        let stored = shorten_home(&canon);
        self.scan.project_roots.push(stored.clone());
        Ok((stored, true))
    }

    /// 移除额外项目扫描目录；返回 `true` 表示已移除
    pub fn remove_project_root(&mut self, raw: &str) -> bool {
        let trimmed = raw.trim();
        let expanded = expand_tilde(trimmed);
        let target = fs::canonicalize(&expanded).unwrap_or(expanded);
        if let Some(pos) = self.scan.project_roots.iter().position(|entry| {
            if entry.trim() == trimmed {
                return true;
            }
            let e_exp = expand_tilde(entry);
            let e_canon = fs::canonicalize(&e_exp).unwrap_or(e_exp);
            e_canon == target
        }) {
            self.scan.project_roots.remove(pos);
            true
        } else {
            false
        }
    }

    /// 按点分键名安全修改配置项并校验范围（供 `devreaper config set` 与 Agent 调用，防止手改损坏 TOML）
    pub fn set_field(&mut self, key: &str, value: &str) -> Result<String, String> {
        let v = value.trim();
        match key {
            "language" => {
                if !matches!(v, "auto" | "zh" | "en") {
                    return Err("language 仅支持: auto | zh | en".into());
                }
                self.language = v.to_string();
            }
            "theme" => {
                if !matches!(v, "auto" | "light" | "dark") {
                    return Err("theme 仅支持: auto | light | dark".into());
                }
                self.theme = v.to_string();
            }
            "guard.tmp_max_gb" => {
                let n: f64 = v.parse().map_err(|_| "需要数字 (5..=500)".to_string())?;
                if !(5.0..=500.0).contains(&n) {
                    return Err("guard.tmp_max_gb 范围必须在 5..=500 之间".into());
                }
                self.guard.tmp_max_gb = n;
            }
            "guard.low_disk_alert_gb" => {
                let n: f64 = v.parse().map_err(|_| "需要数字 (5..=500)".to_string())?;
                if !(5.0..=500.0).contains(&n) {
                    return Err("guard.low_disk_alert_gb 范围必须在 5..=500 之间".into());
                }
                self.guard.low_disk_alert_gb = n;
            }
            "guard.interval_seconds" => {
                let n: u64 = v.parse().map_err(|_| "需要整数 (15..=3600)".to_string())?;
                if !(15..=3600).contains(&n) {
                    return Err("guard.interval_seconds 范围必须在 15..=3600 之间".into());
                }
                self.guard.interval_seconds = n;
            }
            "guard.auto_reap_mode" => {
                if !matches!(v, "quarantine" | "trash" | "permanent") {
                    return Err("guard.auto_reap_mode 仅支持: quarantine | trash | permanent".into());
                }
                self.guard.auto_reap_mode = v.to_string();
            }
            "tmp.keep_latest_per_group" => {
                let n: usize = v.parse().map_err(|_| "需要整数 (1..=30)".to_string())?;
                if !(1..=30).contains(&n) {
                    return Err("tmp.keep_latest_per_group 范围必须在 1..=30 之间".into());
                }
                self.tmp.keep_latest_per_group = n;
            }
            "tmp.min_idle_minutes" => {
                let n: u64 = v.parse().map_err(|_| "需要整数 (5..=1440)".to_string())?;
                if !(5..=1440).contains(&n) {
                    return Err("tmp.min_idle_minutes 范围必须在 5..=1440 之间".into());
                }
                self.tmp.min_idle_minutes = n;
            }
            "tmp.max_keep_age_hours" => {
                let n: u64 = v.parse().map_err(|_| "需要整数 (1..=720)".to_string())?;
                if !(1..=720).contains(&n) {
                    return Err("tmp.max_keep_age_hours 范围必须在 1..=720 之间".into());
                }
                self.tmp.max_keep_age_hours = n;
            }
            "quarantine.retention_hours" => {
                let n: u64 = v.parse().map_err(|_| "需要整数 (1..=168)".to_string())?;
                if !(1..=168).contains(&n) {
                    return Err("quarantine.retention_hours 范围必须在 1..=168 之间".into());
                }
                self.quarantine.retention_hours = n;
            }
            "quarantine.emergency_free_gb" => {
                let n: f64 = v.parse().map_err(|_| "需要数字 (5..=200)".to_string())?;
                if !(5.0..=200.0).contains(&n) {
                    return Err("quarantine.emergency_free_gb 范围必须在 5..=200 之间".into());
                }
                self.quarantine.emergency_free_gb = n;
            }
            "scan.max_depth" => {
                let n: usize = v.parse().map_err(|_| "需要整数 (1..=10)".to_string())?;
                if !(1..=10).contains(&n) {
                    return Err("scan.max_depth 范围必须在 1..=10 之间".into());
                }
                self.scan.max_depth = n;
            }
            "scan.active_days" => {
                let n: u64 = v.parse().map_err(|_| "需要整数 (1..=365)".to_string())?;
                if !(1..=365).contains(&n) {
                    return Err("scan.active_days 范围必须在 1..=365 之间".into());
                }
                self.scan.active_days = n;
            }
            "scan.stale_days" => {
                let n: u64 = v.parse().map_err(|_| "需要整数 (1..=730)".to_string())?;
                if !(1..=730).contains(&n) {
                    return Err("scan.stale_days 范围必须在 1..=730 之间".into());
                }
                self.scan.stale_days = n;
            }
            "scan.max_cleanable_envs" => {
                let n: usize = v.parse().map_err(|_| "需要整数 (1..=200)".to_string())?;
                if !(1..=200).contains(&n) {
                    return Err("scan.max_cleanable_envs 范围必须在 1..=200 之间".into());
                }
                self.scan.max_cleanable_envs = n;
            }
            "scan.max_total_envs" => {
                let n: usize = v.parse().map_err(|_| "需要整数 (5..=500)".to_string())?;
                if !(5..=500).contains(&n) {
                    return Err("scan.max_total_envs 范围必须在 5..=500 之间".into());
                }
                self.scan.max_total_envs = n;
            }
            "scan.scan_home_wide" => {
                self.scan.scan_home_wide = v
                    .parse()
                    .map_err(|_| "需要布尔值: true | false".to_string())?;
            }
            "scan.include_node_modules" => {
                self.scan.include_node_modules = v
                    .parse()
                    .map_err(|_| "需要布尔值: true | false".to_string())?;
            }
            "scan.include_build_artifacts" => {
                self.scan.include_build_artifacts = v
                    .parse()
                    .map_err(|_| "需要布尔值: true | false".to_string())?;
            }
            "session.enabled" => {
                self.session.enabled = v
                    .parse()
                    .map_err(|_| "需要布尔值: true | false".to_string())?;
            }
            "session.auto_manage_tasks" => {
                self.session.auto_manage_tasks = v
                    .parse()
                    .map_err(|_| "需要布尔值: true | false".to_string())?;
            }
            "session.auto_archive_tasks" => {
                self.session.auto_archive_tasks = v
                    .parse()
                    .map_err(|_| "需要布尔值: true | false".to_string())?;
            }
            "session.temp_delta_hint_mb" => {
                let n: u64 = v.parse().map_err(|_| "需要整数 (5..=2048)".to_string())?;
                if !(5..=2048).contains(&n) {
                    return Err("session.temp_delta_hint_mb 范围必须在 5..=2048 之间".into());
                }
                self.session.temp_delta_hint_mb = n;
            }
            "session.session_tmp_warn_gb" => {
                let n: f64 = v.parse().map_err(|_| "需要数字 (0.1..=100)".to_string())?;
                if !(0.1..=100.0).contains(&n) {
                    return Err("session.session_tmp_warn_gb 范围必须在 0.1..=100 之间".into());
                }
                self.session.session_tmp_warn_gb = n;
            }
            "session.guard_duplicate_venv" => {
                self.session.guard_duplicate_venv = v
                    .parse()
                    .map_err(|_| "需要布尔值: true | false".to_string())?;
            }
            "session.retention_days" => {
                let n: u64 = v.parse().map_err(|_| "需要整数 (1..=90)".to_string())?;
                if !(1..=90).contains(&n) {
                    return Err("session.retention_days 范围必须在 1..=90 之间".into());
                }
                self.session.retention_days = n;
            }
            _ => {
                return Err(format!(
                    "不支持的配置键 `{key}`。可用键: language, theme, guard.tmp_max_gb, guard.low_disk_alert_gb, guard.interval_seconds, guard.auto_reap_mode, tmp.keep_latest_per_group, tmp.min_idle_minutes, tmp.max_keep_age_hours, quarantine.retention_hours, quarantine.emergency_free_gb, scan.max_depth, scan.active_days, scan.stale_days, scan.max_cleanable_envs, scan.max_total_envs, scan.scan_home_wide, scan.include_node_modules, scan.include_build_artifacts, session.enabled, session.auto_manage_tasks, session.auto_archive_tasks, session.temp_delta_hint_mb, session.session_tmp_warn_gb, session.guard_duplicate_venv, session.retention_days"
                ));
            }
        }
        Ok(format!("{key} = {v}"))
    }
}

fn read_checked_from(path: &Path) -> Result<Config, String> {
    match fs::read_to_string(path) {
        Ok(raw) if raw.trim().is_empty() => {
            Err(format!("配置文件为空 ({})", path.display()))
        }
        Ok(raw) => toml::from_str(&raw).map_err(|e| format!("解析配置文件失败 ({}): {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(format!("读取配置文件失败 ({}): {e}", path.display())),
    }
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub fn home_dir() -> PathBuf {
    if let Some(h) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(h);
    }
    if let Some(h) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
        return PathBuf::from(h);
    }
    if let (Some(drive), Some(path)) = (std::env::var_os("HOMEDRIVE"), std::env::var_os("HOMEPATH")) {
        let mut s = drive.to_string_lossy().into_owned();
        s.push_str(&path.to_string_lossy());
        if !s.is_empty() {
            return PathBuf::from(s);
        }
    }
    #[cfg(windows)]
    {
        PathBuf::from(r"C:\")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/")
    }
}

pub fn expand_tilde(raw: &str) -> PathBuf {
    if raw == "~" {
        return home_dir();
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix(r"~\")) {
        return home_dir().join(rest);
    }
    PathBuf::from(raw)
}

pub fn shorten_home(path: &Path) -> String {
    let home = home_dir();
    if let Ok(stripped) = path.strip_prefix(&home) {
        if stripped.as_os_str().is_empty() {
            return "~".to_string();
        }
        return format!("~/{}", stripped.display());
    }
    path.display().to_string()
}

/// 轻量通配符匹配（支持 `*` 和 `?`），零额外依赖
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(s) = star_idx {
            pi = s + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn is_forbidden_scan_root(canon: &Path) -> bool {
    #[cfg(windows)]
    {
        let norm = crate::platform::normalize_for_match(canon);
        let lower = norm.to_string_lossy().to_ascii_lowercase();
        let trimmed = lower.trim_end_matches('\\');
        let sys_drive = std::env::var("SystemDrive")
            .unwrap_or_else(|_| "c:".to_string())
            .to_ascii_lowercase();
        if trimmed == sys_drive
            || trimmed == format!("{sys_drive}\\windows")
            || trimmed.starts_with(&format!("{sys_drive}\\windows\\"))
            || trimmed == format!("{sys_drive}\\program files")
            || trimmed == format!("{sys_drive}\\program files (x86)")
            || trimmed == format!("{sys_drive}\\programdata")
            || trimmed == format!("{sys_drive}\\users")
        {
            return true;
        }
        false
    }
    #[cfg(not(windows))]
    {
        const EXACT_FORBIDDEN: &[&str] = &[
            "/",
            "/Volumes",
            "/Library",
            "/usr",
            "/bin",
            "/sbin",
            "/etc",
            "/var",
            "/private",
            "/Applications",
        ];
        if EXACT_FORBIDDEN.iter().any(|p| canon == Path::new(p)) {
            return true;
        }
        const PREFIX_FORBIDDEN: &[&str] = &["/System", "/dev", "/proc", "/sys"];
        PREFIX_FORBIDDEN
            .iter()
            .any(|p| canon == Path::new(p) || canon.starts_with(Path::new(p)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_matching_works() {
        assert!(glob_match("com.apple.*", "com.apple.biomesyncd"));
        assert!(glob_match("codex-*", "codex-daemon-501"));
        assert!(glob_match(".*", ".LINKS"));
        assert!(!glob_match("com.apple.*", "longteng-support.10IeImCZ"));
        assert!(glob_match("OSL_PIPE_*", "OSL_PIPE_501_SingleOfficeIPC"));
    }

    #[test]
    fn allowlist_toggle_handles_tilde_and_user_tmp_patterns() {
        let mut cfg = Config::default();
        let added = cfg.toggle_protected_env(Path::new("~/Project/nonexistent-demo/.venv"));
        assert!(added);
        assert_eq!(cfg.scan.protected_env_paths.len(), 1);
        assert!(cfg.is_protected_env(Path::new("~/Project/nonexistent-demo/.venv")));

        let removed = cfg.toggle_protected_env(Path::new("~/Project/nonexistent-demo/.venv"));
        assert!(!removed);
        assert!(cfg.scan.protected_env_paths.is_empty());

        cfg.toggle_protected_tmp_pattern("my-experiment-*");
        assert_eq!(
            cfg.matching_user_tmp_pattern("my-experiment-01"),
            Some("my-experiment-*")
        );
        assert_eq!(cfg.matching_user_tmp_pattern("com.apple.foo"), None);
    }

    #[test]
    fn project_root_add_remove_and_safety_validation() {
        let mut cfg = Config::default();
        assert!(cfg.add_project_root("").is_err());
        assert!(cfg.add_project_root("relative/path").is_err());
        assert!(cfg.add_project_root("/").is_err());
        assert!(cfg.add_project_root("/System").is_err());
        assert!(cfg.add_project_root("/Volumes").is_err());
        assert!(cfg.add_project_root("/nonexistent-devreaper-root-xyz").is_err());

        let tmp = tempfile::TempDir::new().unwrap();
        let p = tmp.path().display().to_string();
        let (stored, newly_added) = cfg.add_project_root(&p).unwrap();
        assert!(newly_added);
        assert_eq!(cfg.scan.project_roots.len(), 1);

        // Deduplicates duplicate additions
        let (_, second_add) = cfg.add_project_root(&p).unwrap();
        assert!(!second_add);
        assert_eq!(cfg.scan.project_roots.len(), 1);

        // Removes cleanly
        assert!(cfg.remove_project_root(&stored));
        assert!(cfg.scan.project_roots.is_empty());
        assert!(!cfg.remove_project_root(&stored));
    }

    #[test]
    fn malformed_config_returns_error_and_atomic_write_preserves_or_replaces_whole_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert!(read_checked_from(&path).unwrap().scan.max_depth > 0);

        fs::write(&path, "invalid = [toml").unwrap();
        assert!(read_checked_from(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "invalid = [toml");

        let missing_parent_target = dir.path().join("no-such-dir").join("config.toml");
        assert!(write_atomic(&missing_parent_target, b"x = 1").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "invalid = [toml");

        let mut cfg = Config::default();
        cfg.scan.max_depth = 7;
        let body = toml::to_string_pretty(&cfg).unwrap();
        write_atomic(&path, body.as_bytes()).unwrap();
        assert_eq!(read_checked_from(&path).unwrap().scan.max_depth, 7);
    }
}
