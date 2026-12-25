use crate::cleaner::safety::{EXTERNAL_VAULT, in_quarantine};
use crate::config::{Config, home_dir, shorten_home};
use crate::domain::EnvKind;
use crate::scanner::size::{DirSize, SizeCache, measure_path};
use rayon::prelude::*;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

// Retain the original public API for callers of the environment scanner.
pub use super::dev_cache::{
    parse_docker_size, run_cache_clean_cmd, run_cache_clean_cmd_with_timeout, scan_dev_caches,
    scan_dev_caches_cached,
};

#[derive(Debug, Clone)]
pub struct RawEnv {
    pub kind: EnvKind,
    pub name: String,
    pub path: PathBuf,
    pub project_dir: Option<PathBuf>,
    pub size: DirSize,
}

/// 插件化虚拟环境发现接口：新增工具支持只需实现此 Trait 并注册
pub trait EnvDetector: Send + Sync {
    fn name(&self) -> &'static str;
    fn discover_candidates(
        &self,
        config: &Config,
    ) -> Vec<(EnvKind, String, PathBuf, Option<PathBuf>)>;
}

pub struct ProjectEnvDetector;
pub struct CentralEnvDetector;

const PRUNE_DIRS: &[&str] = &[
    ".git",
    "target",
    "dist",
    "build",
    ".next",
    ".nuxt",
    ".svelte-kit",
    "__pycache__",
    ".cache",
    ".cargo",
    ".rustup",
    ".Trash",
    "Library",
    "Pods",
    ".gradle",
    ".m2",
    ".dart_tool",
    ".build",
    ".pytest_cache",
    ".ruff_cache",
    ".mypy_cache",
    ".vite",
    ".vite-temp",
    "site-packages",
    "DerivedData",
];

const HOME_ROOT_SKIP: &[&str] = &[
    "Library",
    "Applications",
    "Movies",
    "Music",
    "Pictures",
    "Downloads",
    "Public",
    "OrbStack",
    "go",
    "AppData",
    "OneDrive",
    "Videos",
    "Contacts",
    "Favorites",
    "Links",
    "Saved Games",
    "Searches",
];

impl EnvDetector for ProjectEnvDetector {
    fn name(&self) -> &'static str {
        "project_envs"
    }

    fn discover_candidates(
        &self,
        config: &Config,
    ) -> Vec<(EnvKind, String, PathBuf, Option<PathBuf>)> {
        let mut results = Vec::new();
        let mut scanned_roots: HashSet<PathBuf> = HashSet::new();

        for root in config.resolved_project_roots() {
            let canon = fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
            if !in_quarantine(&canon) && scanned_roots.insert(canon) {
                walk_project_dir(
                    &root,
                    &root,
                    0,
                    config.scan.max_depth,
                    config.scan.include_node_modules,
                    config.scan.include_build_artifacts,
                    &mut results,
                );
            }
        }

        // 全主目录工作区补扫：自动发现主目录下所有工作区里的虚拟环境与重型可重建目录
        if config.scan.scan_home_wide {
            let home = home_dir();
            if let Ok(rd) = fs::read_dir(&home) {
                for entry in rd.flatten() {
                    let path = entry.path();
                    let Ok(ft) = entry.file_type() else {
                        continue;
                    };
                    if !ft.is_dir() || ft.is_symlink() {
                        continue;
                    }
                    let name = entry.file_name();
                    let name_str = name.to_string_lossy();
                    // 跳过主目录下所有隐藏目录与非代码重目录，保持极速
                    if name_str.starts_with('.') || HOME_ROOT_SKIP.contains(&name_str.as_ref()) {
                        continue;
                    }
                    let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                    if scanned_roots.insert(canon) {
                        walk_project_dir(
                            &home,
                            &path,
                            1,
                            config.scan.max_depth,
                            config.scan.include_node_modules,
                            config.scan.include_build_artifacts,
                            &mut results,
                        );
                    }
                }
            }
        }

        results
    }
}

pub(crate) use super::outputs::is_build_output_name;

/// Session detection only. The action handler and executor require verified().
pub(crate) fn build_output_kind(path: &Path) -> Option<EnvKind> {
    super::outputs::inspect(path).map(|out| out.kind)
}

fn walk_project_dir(
    root: &Path,
    dir: &Path,
    depth: usize,
    max_depth: usize,
    include_node_modules: bool,
    include_build_artifacts: bool,
    out: &mut Vec<(EnvKind, String, PathBuf, Option<PathBuf>)>,
) {
    if depth > max_depth {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };

    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() || ft.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.eq_ignore_ascii_case(EXTERNAL_VAULT)
            || (name_str == "quarantine" && in_quarantine(&path))
        {
            continue;
        }

        // 1. 必须先识别强同级清单校验的重型可重建项目构建/依赖目录，再做剪枝（0 误判源码目录如 Go 的 `internal/build`）
        if include_build_artifacts {
            if let Some(output) = super::outputs::inspect(&path) {
                out.push((
                    output.kind,
                    format_relative_name(root, &path),
                    path,
                    Some(output.project),
                ));
                continue;
            }
            match name_str.as_ref() {
                "Pods" => {
                    if dir.join("Podfile").is_file() {
                        let label = format_relative_name(root, &path);
                        out.push((EnvKind::CocoaPods, label, path, Some(dir.to_path_buf())));
                    }
                    continue;
                }
                "vendor" => {
                    if dir.join("composer.json").is_file() {
                        let label = format_relative_name(root, &path);
                        out.push((EnvKind::PhpVendor, label, path, Some(dir.to_path_buf())));
                        continue;
                    }
                    let bundle = path.join("bundle");
                    if dir.join("Gemfile").is_file() && bundle.is_dir() {
                        let label = format_relative_name(root, &bundle);
                        out.push((EnvKind::RubyBundle, label, bundle, Some(dir.to_path_buf())));
                        continue;
                    }
                    continue; // Go 等手写 vendor 跳过绝不误删
                }
                _ => {}
            }
        }

        if PRUNE_DIRS.contains(&name_str.as_ref()) {
            continue;
        }

        // 2. Python venv (.venv / venv / 含 pyvenv.cfg 的独立环境目录)
        if (name_str == ".venv" || name_str == "venv" || path.join("pyvenv.cfg").is_file())
            && is_valid_python_venv(&path)
        {
            let kind = if is_uv_venv(&path) {
                EnvKind::UvEnv
            } else {
                EnvKind::PythonVenv
            };
            let label = format_relative_name(root, &path);
            let project_dir = path.parent().map(Path::to_path_buf);
            out.push((kind, label, path, project_dir));
            continue; // 命中后立即剪枝，不再向下递归
        }

        // 3. Node node_modules（命中即剪枝，跳过嵌套 node_modules/*/build）
        if name_str == "node_modules" {
            if !include_node_modules {
                continue;
            }
            let label = format_relative_name(root, &path);
            let project_dir = path.parent().map(Path::to_path_buf);
            out.push((EnvKind::NodeModules, label, path, project_dir));
            continue;
        }

        walk_project_dir(
            root,
            &path,
            depth + 1,
            max_depth,
            include_node_modules,
            include_build_artifacts,
            out,
        );
    }
}

/// 仅针对单个项目目录的轻量环境发现（用于 Agent Hook / Session 追踪，绝不触发全主目录遍历）
pub fn discover_envs_in_dir(
    root: &Path,
    max_depth: usize,
    include_node_modules: bool,
    include_build_artifacts: bool,
) -> Vec<(EnvKind, String, PathBuf, Option<PathBuf>)> {
    let mut out = Vec::new();
    if root.is_dir() {
        walk_project_dir(
            root,
            root,
            0,
            max_depth,
            include_node_modules,
            include_build_artifacts,
            &mut out,
        );
    }
    out
}

pub fn is_valid_python_venv(path: &Path) -> bool {
    path.join("pyvenv.cfg").is_file()
        || path.join("bin").join("python").exists()
        || path.join("bin").join("python3").exists()
        || path.join("Scripts").join("python.exe").exists()
}

pub fn is_uv_venv(path: &Path) -> bool {
    fs::read_to_string(path.join("pyvenv.cfg"))
        .map(|s| s.lines().any(|l| l.trim_start().starts_with("uv =")))
        .unwrap_or(false)
}

fn format_relative_name(root: &Path, target: &Path) -> String {
    if let Ok(rel) = target.strip_prefix(root) {
        rel.display().to_string()
    } else {
        shorten_home(target)
    }
}

impl EnvDetector for CentralEnvDetector {
    fn name(&self) -> &'static str {
        "central_envs"
    }

    fn discover_candidates(
        &self,
        config: &Config,
    ) -> Vec<(EnvKind, String, PathBuf, Option<PathBuf>)> {
        let home = home_dir();
        let mut out = Vec::new();

        if config.scan.include_build_artifacts {
            let root = super::outputs::derived_data();
            let mut collect = |path: PathBuf| {
                if let Some(output) = super::outputs::inspect(&path) {
                    out.push((
                        output.kind,
                        format_relative_name(&root, &path),
                        path,
                        Some(output.project),
                    ));
                }
            };
            if fs::symlink_metadata(&root).is_ok_and(|m| m.is_dir()) {
                collect(root.join("ModuleCache.noindex"));
                if let Ok(entries) = fs::read_dir(&root) {
                    for entry in entries
                        .flatten()
                        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    {
                        for child in [
                            "Index.noindex",
                            "Build/Intermediates.noindex",
                            "Build/Products",
                            "SourcePackages",
                            "Logs",
                        ] {
                            collect(entry.path().join(child));
                        }
                    }
                }
            }
        }

        // Conda 集中目录（含环境变量 $CONDA_EXE 反推自定义安装路径）
        let mut conda_roots = vec![
            home.join("miniconda3/envs"),
            home.join("anaconda3/envs"),
            home.join("miniforge3/envs"),
            home.join("mambaforge/envs"),
            home.join("opt/anaconda3/envs"),
            home.join(".conda/envs"),
            PathBuf::from("/opt/conda/envs"),
        ];
        if let Some(exe) = std::env::var_os("CONDA_EXE").map(PathBuf::from)
            && let Some(base) = exe.parent().and_then(Path::parent)
        {
            conda_roots.push(base.join("envs"));
        }
        for root in conda_roots {
            collect_child_envs(&root, EnvKind::Conda, "conda", &mut out, |p| {
                p.join("conda-meta").is_dir()
                    || p.join("bin").is_dir()
                    || p.join("Scripts").is_dir()
            });
        }

        // Poetry 集中目录（兼容 $POETRY_CACHE_DIR 与 Windows %LOCALAPPDATA%）
        let mut poetry_roots = vec![
            home.join(".cache/pypoetry/virtualenvs"),
            home.join("Library/Caches/pypoetry/virtualenvs"),
        ];
        if let Some(la) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            poetry_roots.push(PathBuf::from(&la).join("pypoetry/Cache/virtualenvs"));
        }
        if let Some(pc) = std::env::var_os("POETRY_CACHE_DIR").map(PathBuf::from) {
            poetry_roots.push(pc.join("virtualenvs"));
        }
        for root in poetry_roots {
            collect_child_envs(
                &root,
                EnvKind::Poetry,
                "poetry",
                &mut out,
                is_valid_python_venv,
            );
        }

        // Pipenv / Virtualenvwrapper
        collect_child_envs(
            &home.join(".local/share/virtualenvs"),
            EnvKind::PythonVenv,
            "pipenv",
            &mut out,
            is_valid_python_venv,
        );
        collect_child_envs(
            &home.join(".virtualenvs"),
            EnvKind::PythonVenv,
            "venv",
            &mut out,
            is_valid_python_venv,
        );

        // Pyenv versions（兼容 $PYENV_ROOT 与 pyenv-win）
        let pyenv_root = std::env::var_os("PYENV_ROOT")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".pyenv"));
        collect_child_envs(
            &pyenv_root.join("versions"),
            EnvKind::Pyenv,
            "pyenv",
            &mut out,
            |p| p.join("bin").is_dir() || p.join("python.exe").is_file(),
        );
        collect_child_envs(
            &pyenv_root.join("pyenv-win/versions"),
            EnvKind::Pyenv,
            "pyenv",
            &mut out,
            |p| p.join("python.exe").is_file(),
        );

        // uv tools envs
        collect_child_envs(
            &home.join(".local/share/uv/tools"),
            EnvKind::UvEnv,
            "uv-tool",
            &mut out,
            is_valid_python_venv,
        );
        if let Some(ad) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
            collect_child_envs(
                &PathBuf::from(ad).join("uv/tools"),
                EnvKind::UvEnv,
                "uv-tool",
                &mut out,
                is_valid_python_venv,
            );
        }

        out
    }
}

fn collect_child_envs(
    root: &Path,
    kind: EnvKind,
    prefix: &str,
    out: &mut Vec<(EnvKind, String, PathBuf, Option<PathBuf>)>,
    validator: impl Fn(&Path) -> bool,
) {
    let Ok(rd) = fs::read_dir(root) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() || ft.is_symlink() {
            continue;
        }
        if validator(&path) {
            let name = format!("{prefix}:{}", entry.file_name().to_string_lossy());
            let project_dir = read_bound_project_dir(&path);
            out.push((kind, name, path, project_dir));
        }
    }
}

/// 读取集中虚拟环境中记录的原项目路径（.project / editable .pth）
fn read_bound_project_dir(env_path: &Path) -> Option<PathBuf> {
    if let Ok(raw) = fs::read_to_string(env_path.join(".project")) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    // 检查 site-packages 下的 editable 安装记录（兼容 Unix lib/pythonX.Y 和 Windows Lib/site-packages）
    let mut site_dirs = Vec::new();
    let win_sp = env_path.join("Lib").join("site-packages");
    if win_sp.is_dir() {
        site_dirs.push(win_sp);
    }
    if let Ok(rd) = fs::read_dir(env_path.join("lib")) {
        for py_dir in rd.flatten() {
            let sp = py_dir.path().join("site-packages");
            if sp.is_dir() {
                site_dirs.push(sp);
            }
        }
    }
    for sp in site_dirs {
        let Ok(sp_rd) = fs::read_dir(&sp) else {
            continue;
        };
        for item in sp_rd.flatten() {
            let p = item.path();
            if p.extension().and_then(|e| e.to_str()) == Some("pth")
                && let Ok(content) = fs::read_to_string(&p)
            {
                for line in content.lines() {
                    let l = line.trim();
                    let is_abs_path = l.starts_with('/')
                        || (l.len() >= 3
                            && l.as_bytes()[0].is_ascii_alphabetic()
                            && l.as_bytes()[1] == b':'
                            && (l.as_bytes()[2] == b'\\' || l.as_bytes()[2] == b'/'));
                    if is_abs_path && !l.contains("site-packages") {
                        return Some(PathBuf::from(l));
                    }
                }
            }
        }
    }
    None
}

/// 并发发现并计算所有虚拟环境体积（支持传入 SizeCache，二次刷新极速命中）
pub fn discover_all_envs(config: &Config) -> Vec<RawEnv> {
    discover_all_envs_cached(config, None)
}

/// 仅发现虚拟环境目录路径（不遍历测量体积，几十毫秒即可完成，专供 `devreaper check` 计数）
pub fn discover_env_candidates(
    config: &Config,
) -> Vec<(EnvKind, String, PathBuf, Option<PathBuf>)> {
    // 显式限定项目根且不扫全盘时，不混入中央环境（uv/poetry/conda 等全局目录）
    let scoped_only = !config.scan.project_roots.is_empty() && !config.scan.scan_home_wide;
    let detectors: Vec<Box<dyn EnvDetector>> = if scoped_only {
        vec![Box::new(ProjectEnvDetector)]
    } else {
        vec![Box::new(ProjectEnvDetector), Box::new(CentralEnvDetector)]
    };

    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    for det in &detectors {
        let _ = det.name();
        for item in det.discover_candidates(config) {
            let key = fs::canonicalize(&item.2).unwrap_or_else(|_| item.2.clone());
            if !in_quarantine(&key) && seen.insert(key) {
                // Split out Vite's default generated cache only in the host
                // inventory. Agent ledgers already account for node_modules.
                if config.scan.include_build_artifacts && item.0 == EnvKind::NodeModules {
                    for child in [".vite", ".vite-temp"] {
                        let path = item.2.join(child);
                        if let Some(output) = super::outputs::inspect(&path)
                            && seen.insert(fs::canonicalize(&path).unwrap_or_else(|_| path.clone()))
                        {
                            candidates.push((
                                output.kind,
                                format!("{}/{child}", item.1),
                                path,
                                Some(output.project),
                            ));
                        }
                    }
                }
                candidates.push(item);
            }
        }
    }
    candidates
}

pub fn discover_all_envs_cached(
    config: &Config,
    size_cache: Option<&mut SizeCache>,
) -> Vec<RawEnv> {
    let candidates = discover_env_candidates(config);

    let raw: Vec<RawEnv> = if let Some(cache) = size_cache {
        let paths: Vec<PathBuf> = candidates.iter().map(|c| c.2.clone()).collect();
        let measured = cache.measure_batch_parallel(&paths);
        candidates
            .into_iter()
            .map(|(kind, name, path, project_dir)| {
                let size = measured.get(&path).copied().unwrap_or_default();
                RawEnv {
                    kind,
                    name,
                    path,
                    project_dir,
                    size,
                }
            })
            .collect()
    } else {
        candidates
            .into_par_iter()
            .map(|(kind, name, path, project_dir)| {
                let size = measure_path(&path);
                RawEnv {
                    kind,
                    name,
                    path,
                    project_dir,
                    size,
                }
            })
            .collect()
    };

    // 过滤小于 1 MiB 的微小构建子模块目录（如 Maven 小子模块 target），保持清单清爽聚焦大户
    raw.into_iter()
        .filter(|e| match e.kind {
            EnvKind::RustTarget | EnvKind::JavaBuild | EnvKind::FrontendCache => {
                e.size.bytes >= 1024 * 1024
            }
            _ => !e.kind.is_build_artifact() || e.size.bytes > 0,
        })
        .collect()
}
