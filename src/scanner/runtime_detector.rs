use crate::config::home_dir;
use crate::domain::{EnvEntry, RuntimeCategory, SystemRuntime, stable_path_id};
use crate::i18n::{is_zh, tr};
use crate::platform::disk::path_dev_id;
use crate::scanner::size::SizeCache;
use std::collections::HashSet;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

struct RawRuntime {
    category: RuntimeCategory,
    name: String,
    manager: String,
    version: String,
    path: PathBuf,
    measure_dir: bool,
    note: String,
}

/// 跨平台通用盘点本机所有正式基础环境与工具链：
/// 1) 优先读取标准环境变量 ($JAVA_HOME / $GOROOT / $FNM_DIR / $NVM_DIR / $RUSTUP_HOME / $PYENV_ROOT / $SDKMAN_DIR / $CONDA_PREFIX 等)
/// 2) 扫描主流版本管理器多版本目录（计算真实体积）
/// 3) 扫描系统 `$PATH` 动态补漏（零漏检，且按规范路径去重不重复）
/// 4) 反查每个正式 Python 被多少个项目 `.venv` 依赖
pub fn scan_system_runtimes(
    envs: &[EnvEntry],
    size_cache: Option<&mut SizeCache>,
) -> Vec<SystemRuntime> {
    let home = home_dir();
    let mut raw: Vec<RawRuntime> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    let mut push_unique = |item: RawRuntime| {
        let key = fs::canonicalize(&item.path).unwrap_or_else(|_| item.path.clone());
        if seen.insert(key) {
            raw.push(item);
        }
    };

    // =========================================================================
    // 1. Python 正式基础环境（uv / Homebrew / pyenv / Conda / 官方框架 / 系统）
    // =========================================================================
    for py_dir in list_real_subdirs(&home.join(".local/share/uv/python")) {
        let dir_name = file_name_str(&py_dir);
        if dir_name.starts_with('.') {
            continue;
        }
        let ver = extract_uv_python_version(&dir_name);
        push_unique(RawRuntime {
            category: RuntimeCategory::Python,
            name: format!("Python {ver} (uv)"),
            manager: "uv".into(),
            version: ver,
            path: py_dir,
            measure_dir: true,
            note: tr(
                "uv 托管的正式 Python 基础解释器，项目 .venv 底层指向它，不需要清理",
                "uv-managed base Python interpreter used by project .venv environments",
            )
            .into(),
        });
    }

    for cellar in homebrew_cellar_dirs() {
        if let Ok(rd) = fs::read_dir(&cellar) {
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with("python@") || name == "python" {
                    for ver_dir in list_real_subdirs(&entry.path()) {
                        let ver = file_name_str(&ver_dir);
                        push_unique(RawRuntime {
                            category: RuntimeCategory::Python,
                            name: format!("Python {ver} (Homebrew)"),
                            manager: "Homebrew".into(),
                            version: ver,
                            path: ver_dir,
                            measure_dir: true,
                            note: tr(
                                "Homebrew 安装的正式 Python 运行时，建议用 brew 管理",
                                "Homebrew Python runtime; manage via brew rather than deleting",
                            )
                            .into(),
                        });
                    }
                }
            }
        }
    }

    let pyenv_root = env_path("PYENV_ROOT").unwrap_or_else(|| home.join(".pyenv"));
    for ver_dir in list_real_subdirs(&pyenv_root.join("versions")) {
        let ver = file_name_str(&ver_dir);
        if ver_dir.join("bin/python").exists() || ver_dir.join("bin/python3").exists() {
            push_unique(RawRuntime {
                category: RuntimeCategory::Python,
                name: format!("Python {ver} (pyenv)"),
                manager: "pyenv".into(),
                version: ver,
                path: ver_dir,
                measure_dir: true,
                note: tr(
                    "pyenv 管理的正式 Python 版本，建议通过 pyenv uninstall 管理",
                    "pyenv-managed Python version; manage via `pyenv uninstall`",
                )
                .into(),
            });
        }
    }

    let mut conda_bases = vec![
        home.join("miniconda3"),
        home.join("anaconda3"),
        home.join("miniforge3"),
        home.join("mambaforge"),
        PathBuf::from("/opt/conda"),
    ];
    if let Some(exe) = env_path("CONDA_EXE")
        && let Some(base) = exe.parent().and_then(Path::parent)
    {
        conda_bases.push(base.to_path_buf());
    }
    for base in conda_bases {
        if base.join("conda-meta").is_dir() {
            let ver = read_cmd_version(&base.join("bin/python").to_string_lossy(), &["--version"])
                .unwrap_or_else(|| "base".into());
            push_unique(RawRuntime {
                category: RuntimeCategory::Python,
                name: format!("Conda base ({})", file_name_str(&base)),
                manager: "Conda".into(),
                version: ver,
                path: base,
                measure_dir: true,
                note: tr(
                    "Conda 主发行版底座（子环境单独在虚拟环境页管理）",
                    "Primary Conda base installation (manage child envs separately)",
                )
                .into(),
            });
        }
    }

    #[cfg(target_os = "macos")]
    for ver_dir in list_real_subdirs(Path::new("/Library/Frameworks/Python.framework/Versions")) {
        let ver = file_name_str(&ver_dir);
        if ver != "Current" {
            push_unique(RawRuntime {
                category: RuntimeCategory::Python,
                name: format!("Python {ver} (python.org)"),
                manager: "Official Installer".into(),
                version: ver,
                path: ver_dir,
                measure_dir: true,
                note: tr("python.org 官方安装包 Python 框架", "Official python.org framework").into(),
            });
        }
    }

    // =========================================================================
    // 2. Node.js 正式基础环境（$FNM_DIR / $NVM_DIR / Volta / mise / asdf / Homebrew）
    // =========================================================================
    let mut fnm_roots = vec![
        home.join(".local/share/fnm/node-versions"),
        home.join("Library/Application Support/fnm/node-versions"),
    ];
    if let Some(d) = env_path("FNM_DIR") {
        fnm_roots.insert(0, d.join("node-versions"));
    }
    for root in fnm_roots {
        for ver_dir in list_real_subdirs(&root) {
            let ver = file_name_str(&ver_dir);
            if ver.starts_with('.') {
                continue;
            }
            push_unique(RawRuntime {
                category: RuntimeCategory::Node,
                name: format!("Node.js {ver} (fnm)"),
                manager: "fnm".into(),
                version: ver,
                path: ver_dir,
                measure_dir: true,
                note: tr(
                    "fnm 管理的正式 Node.js 运行时，不需要清理",
                    "fnm-managed official Node.js runtime; do not delete",
                )
                .into(),
            });
        }
    }

    let nvm_root = env_path("NVM_DIR")
        .unwrap_or_else(|| home.join(".nvm"))
        .join("versions/node");
    let volta_root = env_path("VOLTA_HOME")
        .unwrap_or_else(|| home.join(".volta"))
        .join("tools/image/node");
    let mise_root = env_path("MISE_DATA_DIR")
        .unwrap_or_else(|| home.join(".local/share/mise"))
        .join("installs/node");
    let asdf_root = env_path("ASDF_DATA_DIR")
        .unwrap_or_else(|| home.join(".asdf"))
        .join("installs/nodejs");

    for (root, mgr) in [
        (nvm_root, "nvm"),
        (volta_root, "Volta"),
        (mise_root, "mise"),
        (asdf_root, "asdf"),
    ] {
        for ver_dir in list_real_subdirs(&root) {
            let ver = file_name_str(&ver_dir);
            if ver.starts_with('.') {
                continue;
            }
            push_unique(RawRuntime {
                category: RuntimeCategory::Node,
                name: format!("Node.js {ver} ({mgr})"),
                manager: mgr.into(),
                version: ver,
                path: ver_dir,
                measure_dir: true,
                note: tr(
                    "版本管理器安装的正式 Node.js 运行时，不需要清理",
                    "Managed official Node.js runtime; keep intact",
                )
                .into(),
            });
        }
    }

    for cellar in homebrew_cellar_dirs() {
        for ver_dir in list_real_subdirs(&cellar.join("node")) {
            let ver = file_name_str(&ver_dir);
            push_unique(RawRuntime {
                category: RuntimeCategory::Node,
                name: format!("Node.js {ver} (Homebrew)"),
                manager: "Homebrew".into(),
                version: ver,
                path: ver_dir,
                measure_dir: true,
                note: tr("Homebrew 安装的正式 Node.js 运行时", "Homebrew Node.js runtime").into(),
            });
        }
    }

    // =========================================================================
    // 3. Rust 工具链 ($RUSTUP_HOME / ~/.rustup)
    // =========================================================================
    let rustup_home = env_path("RUSTUP_HOME").unwrap_or_else(|| home.join(".rustup"));
    for tc_dir in list_real_subdirs(&rustup_home.join("toolchains")) {
        let tc_name = file_name_str(&tc_dir);
        let ver = read_cmd_version(&tc_dir.join("bin/rustc").to_string_lossy(), &["--version"])
            .unwrap_or_else(|| tc_name.clone());
        push_unique(RawRuntime {
            category: RuntimeCategory::Rust,
            name: format!("Rust ({})", tc_name.split('-').next().unwrap_or(&tc_name)),
            manager: "rustup".into(),
            version: ver,
            path: tc_dir,
            measure_dir: true,
            note: tr(
                "rustup 管理的正式 Rust 编译器工具链，不需要清理",
                "rustup official Rust toolchain; keep intact",
            )
            .into(),
        });
    }

    // =========================================================================
    // 4. Go 正式环境 ($GOROOT / ~/.local/share/go / /usr/local/go / Homebrew)
    // =========================================================================
    let mut go_dirs = vec![home.join(".local/share/go"), PathBuf::from("/usr/local/go")];
    if let Some(goroot) = env_path("GOROOT") {
        go_dirs.insert(0, goroot);
    }
    for go_dir in go_dirs {
        if go_dir.join("bin/go").exists() {
            let ver = fs::read_to_string(go_dir.join("VERSION"))
                .ok()
                .and_then(|s| s.lines().next().map(str::to_string))
                .or_else(|| {
                    read_cmd_version(&go_dir.join("bin/go").to_string_lossy(), &["version"])
                })
                .unwrap_or_else(|| "go".into());
            push_unique(RawRuntime {
                category: RuntimeCategory::Go,
                name: format!("Go ({ver})"),
                manager: "Official Go".into(),
                version: ver,
                path: go_dir,
                measure_dir: true,
                note: tr(
                    "正式 Go 语言编译器与标准库目录，不需要清理",
                    "Official Go compiler & stdlib installation",
                )
                .into(),
            });
        }
    }
    for cellar in homebrew_cellar_dirs() {
        for ver_dir in list_real_subdirs(&cellar.join("go")) {
            let ver = file_name_str(&ver_dir);
            push_unique(RawRuntime {
                category: RuntimeCategory::Go,
                name: format!("Go {ver} (Homebrew)"),
                manager: "Homebrew".into(),
                version: ver,
                path: ver_dir,
                measure_dir: true,
                note: tr("Homebrew 安装的正式 Go 运行时", "Homebrew Go runtime").into(),
            });
        }
    }

    // =========================================================================
    // 5. Java / JDK & Maven ($JAVA_HOME / $MAVEN_HOME / 系统 JVM / SDKMAN / 通用本地工具目录)
    // =========================================================================
    if let Some(jh) = env_path("JAVA_HOME")
        && is_valid_jdk_dir(&jh)
    {
        let name = file_name_str(&jh);
        push_unique(RawRuntime {
            category: RuntimeCategory::Java,
            name: format!("JDK ({name})"),
            manager: "$JAVA_HOME".into(),
            version: name,
            path: jh,
            measure_dir: true,
            note: tr("环境变量 JAVA_HOME 指向的正式 JDK，不需要清理", "JDK pointed by $JAVA_HOME")
                .into(),
        });
    }

    for env_var in ["MAVEN_HOME", "M2_HOME"] {
        if let Some(mh) = env_path(env_var)
            && mh.join("bin/mvn").exists()
        {
            let name = file_name_str(&mh);
            push_unique(RawRuntime {
                category: RuntimeCategory::Tool,
                name: format!("Maven ({name})"),
                manager: format!("${env_var}"),
                version: name,
                path: mh,
                measure_dir: true,
                note: tr("Java 构建工具 Maven 正式目录", "Official Apache Maven directory").into(),
            });
        }
    }

    let sdkman_java = env_path("SDKMAN_DIR")
        .unwrap_or_else(|| home.join(".sdkman"))
        .join("candidates/java");
    let jvm_roots = [
        PathBuf::from("/Library/Java/JavaVirtualMachines"),
        home.join("Library/Java/JavaVirtualMachines"),
        PathBuf::from("/usr/lib/jvm"),
        sdkman_java,
    ];
    for root in jvm_roots {
        for jdk_dir in list_real_subdirs(&root) {
            let name = file_name_str(&jdk_dir);
            if name == "current" || !is_valid_jdk_dir(&jdk_dir) {
                continue;
            }
            push_unique(RawRuntime {
                category: RuntimeCategory::Java,
                name: format!("JDK ({name})"),
                manager: "JVM".into(),
                version: name,
                path: jdk_dir,
                measure_dir: true,
                note: tr("本机安装的正式 Java JDK 运行时，不需要清理", "Official JDK installation")
                    .into(),
            });
        }
    }

    // 通用本地手动解压工具目录（~/tools、~/opt、/opt）：仅按真实可执行文件特征 (bin/java, bin/mvn, bin/go) 识别，绝不靠目录名硬猜
    for opt_root in [home.join("tools"), home.join("opt"), PathBuf::from("/opt")] {
        for dir in list_real_subdirs(&opt_root) {
            let orig = file_name_str(&dir);
            if is_valid_jdk_dir(&dir) {
                push_unique(RawRuntime {
                    category: RuntimeCategory::Java,
                    name: format!("JDK ({orig})"),
                    manager: "Local JDK".into(),
                    version: orig,
                    path: dir,
                    measure_dir: true,
                    note: tr(
                        "本地安装的正式 Java JDK 目录，不需要清理",
                        "Locally installed JDK runtime",
                    )
                    .into(),
                });
            } else if dir.join("bin/mvn").exists() {
                push_unique(RawRuntime {
                    category: RuntimeCategory::Tool,
                    name: format!("Maven ({orig})"),
                    manager: "Local Tool".into(),
                    version: orig,
                    path: dir,
                    measure_dir: true,
                    note: tr("本地安装的 Maven 构建工具目录", "Locally installed Maven directory")
                        .into(),
                });
            } else if dir.join("bin/go").exists() && dir.join("VERSION").is_file() {
                let ver = fs::read_to_string(dir.join("VERSION"))
                    .ok()
                    .and_then(|s| s.lines().next().map(str::to_string))
                    .unwrap_or_else(|| orig.clone());
                push_unique(RawRuntime {
                    category: RuntimeCategory::Go,
                    name: format!("Go ({ver})"),
                    manager: "Local Go".into(),
                    version: ver,
                    path: dir,
                    measure_dir: true,
                    note: tr("本地安装的正式 Go 工具链目录", "Locally installed Go toolchain")
                        .into(),
                });
            }
        }
    }

    // =========================================================================
    // 6. 动态扫描 `$PATH` 补漏（跨 macOS / Linux 任意自定义安装路径零漏检）
    // =========================================================================
    drop(push_unique);
    let covered_dirs: Vec<PathBuf> = raw
        .iter()
        .filter(|r| r.measure_dir)
        .map(|r| fs::canonicalize(&r.path).unwrap_or_else(|_| r.path.clone()))
        .collect();

    let path_probes: &[(&str, RuntimeCategory, &[&str], &str)] = &[
        ("python3", RuntimeCategory::Python, &["--version"], "Python"),
        ("node", RuntimeCategory::Node, &["--version"], "Node.js"),
        ("bun", RuntimeCategory::Node, &["--version"], "Bun"),
        ("deno", RuntimeCategory::Node, &["--version"], "Deno"),
        ("rustc", RuntimeCategory::Rust, &["--version"], "Rust"),
        ("go", RuntimeCategory::Go, &["version"], "Go"),
        ("java", RuntimeCategory::Java, &["-version"], "Java"),
        ("ruby", RuntimeCategory::Ruby, &["--version"], "Ruby"),
        ("php", RuntimeCategory::Tool, &["--version"], "PHP"),
        ("docker", RuntimeCategory::Container, &["--version"], "Docker"),
        ("podman", RuntimeCategory::Container, &["--version"], "Podman"),
        ("uv", RuntimeCategory::Tool, &["--version"], "uv"),
    ];

    for &(bin_name, category, ver_args, display_prefix) in path_probes {
        let Some(bin_path) = find_executable_in_path(bin_name) else {
            continue;
        };
        let canon = fs::canonicalize(&bin_path).unwrap_or_else(|_| bin_path.clone());
        // 若该二进制已经属于上面发现的某个正式工具链目录，或是版本管理器代理 shim，直接跳过避免重复
        if covered_dirs.iter().any(|dir| canon.starts_with(dir))
            || is_redundant_manager_shim(&bin_path, bin_name, category, &raw)
        {
            continue;
        }
        // 验证可执行并拿到真实版本（自动跳过 macOS 未安装 JDK 时的 `/usr/bin/java` 空壳存根）
        let Some(ver) = read_cmd_version(&bin_path.to_string_lossy(), ver_args) else {
            continue;
        };
        let mgr = classify_binary_manager(&bin_path, bin_name);
        if seen.insert(canon) {
            raw.push(RawRuntime {
                category,
                name: format!("{display_prefix} ({mgr})"),
                manager: mgr.to_string(),
                version: ver,
                path: bin_path,
                measure_dir: false,
                note: tr(
                    "通过系统 PATH 发现的正式基础运行时/工具，不需要清理",
                    "Official runtime/tool discovered via system $PATH; do not clean",
                )
                .into(),
            });
        }
    }

    // 批量利用 SizeCache 并行测量工具链目录体积
    let dir_paths: Vec<PathBuf> = raw
        .iter()
        .filter(|r| r.measure_dir)
        .map(|r| r.path.clone())
        .collect();

    let size_map = if let Some(cache) = size_cache {
        cache.measure_batch_parallel(&dir_paths)
    } else {
        let mut local = SizeCache::default();
        local.measure_batch_parallel(&dir_paths)
    };

    // 预解析所有 Python 虚拟环境的 `pyvenv.cfg` -> home 路径，反查每个正式 Python 被哪些项目依赖
    let venv_homes: Vec<(String, PathBuf)> = envs
        .iter()
        .filter(|e| e.kind.is_python())
        .filter_map(|e| read_pyvenv_home(&e.path).map(|h| (e.name.clone(), h)))
        .collect();

    let mut runtimes: Vec<SystemRuntime> = raw
        .into_iter()
        .map(|r| {
            let size_bytes = if r.measure_dir {
                size_map.get(&r.path).map(|s| s.bytes).unwrap_or(0)
            } else {
                0
            };

            let mut used_by = Vec::new();
            if r.category == RuntimeCategory::Python {
                let canon_rt = fs::canonicalize(&r.path).unwrap_or_else(|_| r.path.clone());
                let rt_parent = canon_rt.parent().unwrap_or(&canon_rt);
                for (env_name, home_path) in &venv_homes {
                    let canon_home =
                        fs::canonicalize(home_path).unwrap_or_else(|_| home_path.clone());
                    let matched = if r.measure_dir {
                        canon_home.starts_with(&canon_rt)
                    } else {
                        canon_home == rt_parent
                            || (canon_home.to_string_lossy().contains("CommandLineTools")
                                && r.path == Path::new("/usr/bin/python3"))
                    };
                    if matched {
                        used_by.push(env_name.clone());
                    }
                }
            }

            let note = if !used_by.is_empty() {
                if is_zh() {
                    format!(
                        "正被 {} 个项目虚拟环境依赖，删除会导致这些环境全部损坏",
                        used_by.len()
                    )
                } else {
                    format!(
                        "Required by {} project venv(s); deleting would break them all",
                        used_by.len()
                    )
                }
            } else {
                r.note
            };

            SystemRuntime {
                id: stable_path_id(&r.path),
                category: r.category,
                name: r.name,
                manager: r.manager,
                version: r.version,
                dev_id: path_dev_id(&r.path),
                path: r.path,
                size_bytes,
                used_by_envs: used_by,
                note,
            }
        })
        .collect();

    runtimes.sort_by(|a, b| {
        a.category
            .cmp(&b.category)
            .then_with(|| b.used_by_envs.len().cmp(&a.used_by_envs.len()))
            .then_with(|| b.size_bytes.cmp(&a.size_bytes))
    });
    runtimes
}

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.exists())
}

fn homebrew_cellar_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/opt/homebrew/Cellar"),
        PathBuf::from("/usr/local/Cellar"),
        PathBuf::from("/home/linuxbrew/.linuxbrew/Cellar"),
    ];
    if let Some(prefix) = env_path("HOMEBREW_PREFIX") {
        dirs.insert(0, prefix.join("Cellar"));
    }
    dirs.into_iter().filter(|d| d.is_dir()).collect()
}

fn is_valid_jdk_dir(dir: &Path) -> bool {
    dir.join("bin/java").exists() || dir.join("Contents/Home/bin/java").exists()
}

/// 纯 Rust 扫描 `$PATH`（加常见系统/用户 bin 目录兜底），找到可执行文件
pub(super) fn find_executable_in_path(bin_name: &str) -> Option<PathBuf> {
    let mut search_dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();

    let home = home_dir();
    for fallback in [
        home.join(".local/bin"),
        home.join(".cargo/bin"),
        home.join(".bun/bin"),
        home.join(".deno/bin"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
    ] {
        if !search_dirs.contains(&fallback) {
            search_dirs.push(fallback);
        }
    }

    for dir in search_dirs {
        // 跳过当前 shell 临时激活的项目虚拟环境目录，避免把项目 `.venv/bin/python3` 或 `.venv\Scripts\python.exe` 误当成系统正式运行时
        let dir_s = dir.to_string_lossy().replace('\\', "/");
        if dir_s.contains("/.venv/")
            || dir_s.ends_with("/.venv/bin")
            || dir_s.ends_with("/.venv/Scripts")
            || dir_s.contains("/venv/")
            || dir_s.ends_with("/venv/bin")
            || dir_s.ends_with("/venv/Scripts")
            || dir_s.contains("/.virtualenv/")
        {
            continue;
        }
        #[cfg(unix)]
        {
            let candidate = dir.join(bin_name);
            if let Ok(meta) = fs::metadata(&candidate)
                && meta.is_file()
                && (meta.permissions().mode() & 0o111) != 0
            {
                return Some(candidate);
            }
        }
        #[cfg(windows)]
        {
            for ext in [".exe", ".cmd", ".bat", ""] {
                let candidate = dir.join(format!("{bin_name}{ext}"));
                if let Ok(meta) = fs::metadata(&candidate)
                    && meta.is_file()
                {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// 过滤版本管理器的代理垫片（shim），避免已有真实工具链目录时重复列出一条 PATH 项
fn is_redundant_manager_shim(
    bin_path: &Path,
    bin_name: &str,
    category: RuntimeCategory,
    existing: &[RawRuntime],
) -> bool {
    let has_category = existing.iter().any(|r| r.category == category);
    if !has_category {
        return false;
    }
    let s = bin_path.to_string_lossy();
    if bin_name == "rustc" {
        if s.contains("/.cargo/bin/") {
            return true;
        }
        if let Some(cargo_home) = env_path("CARGO_HOME")
            && bin_path.starts_with(cargo_home.join("bin"))
        {
            return true;
        }
    }
    if s.contains("/shims/") || s.contains("/.volta/bin/") {
        return true;
    }
    #[cfg(target_os = "macos")]
    if bin_name == "java" && bin_path == Path::new("/usr/bin/java") {
        return true;
    }
    false
}

fn classify_binary_manager(path: &Path, bin_name: &str) -> &'static str {
    let s = path.to_string_lossy();
    if bin_name == "docker" {
        if Path::new("/Applications/OrbStack.app").exists() {
            return "OrbStack";
        }
        if Path::new("/Applications/Docker.app").exists() {
            return "Docker Desktop";
        }
        return "Docker CLI";
    }
    if s.starts_with("/usr/bin/") {
        return if cfg!(target_os = "macos") {
            "macOS System"
        } else {
            "System"
        };
    }
    if s.contains("homebrew") || s.contains("linuxbrew") {
        return "Homebrew";
    }
    if s.contains("/.bun/") {
        return "Bun";
    }
    if s.contains("/.deno/") {
        return "Deno";
    }
    if s.contains("/.local/bin/") {
        return "User Local";
    }
    "PATH"
}

fn list_real_subdirs(root: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if let Ok(ft) = entry.file_type()
            && ft.is_dir()
            && !ft.is_symlink()
        {
            dirs.push(p);
        }
    }
    dirs
}

fn file_name_str(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

fn extract_uv_python_version(dir_name: &str) -> String {
    dir_name
        .strip_prefix("cpython-")
        .and_then(|rest| rest.split('-').next())
        .unwrap_or(dir_name)
        .to_string()
}

fn read_pyvenv_home(env_path: &Path) -> Option<PathBuf> {
    let raw = fs::read_to_string(env_path.join("pyvenv.cfg")).ok()?;
    for line in raw.lines() {
        if let Some((k, v)) = line.split_once('=')
            && k.trim() == "home"
        {
            return Some(PathBuf::from(v.trim()));
        }
    }
    None
}

fn read_cmd_version(bin: &str, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    let out =
        crate::platform::exec::run_bounded(&mut cmd, std::time::Duration::from_millis(1500))?;
    if !out.status.success() {
        return None;
    }
    // 兼容 stdout（多数工具）和 stderr（如 `java -version`）
    let stdout = String::from_utf8_lossy(&out.stdout);
    if let Some(line) = stdout.lines().next().map(str::trim).filter(|s| !s.is_empty()) {
        return Some(line.to_string());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    stderr
        .lines()
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}
