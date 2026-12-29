//! Git deliberately leaves ignored files out of "dirty" status, but deletes
//! them with the worktree. Check them separately at preview and confirmation.
use super::{GIT_QUERY_TIMEOUT, query_git_status, run_git_read};
use crate::config::Config;
use crate::domain::EnvKind;
use crate::i18n::{is_zh, tr};
use crate::scanner::{env_detector::is_valid_python_venv, outputs};
use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

#[derive(Default)]
pub(super) struct LocalFiles {
    pub status: Option<(usize, usize)>,
    pub env_files: Vec<String>,
    pub ignored_local_count: Option<usize>,
    first_ignored: Option<String>,
}

impl LocalFiles {
    pub fn inspect(root: &Path, config: &Config) -> Self {
        let status = query_git_status(root);
        let dir = root.to_owned();
        let node = config.scan.include_node_modules;
        let builds = config.scan.include_build_artifacts;
        let listing = run_git_read(
            root,
            &[
                "-c",
                "core.untrackedCache=false",
                "ls-files",
                "--others",
                "--ignored",
                "--exclude-standard",
                "-z",
            ],
            GIT_QUERY_TIMEOUT,
            move |pipe| Self::read_ignored(BufReader::new(pipe), &dir, node, builds),
        );
        let mut files = match listing {
            Ok((files, warnings)) if warnings.is_empty() => files,
            _ => Self::default(),
        };
        files.status = status;
        // Preserve the original root .env protection even for tracked files.
        if files.check_root_env(root).is_err() {
            files.ignored_local_count = None;
        }
        files.env_files.sort();
        files.env_files.dedup();
        files
    }

    fn check_root_env(&mut self, root: &Path) -> io::Result<()> {
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if is_env(&name) && entry.file_type()?.is_file() {
                self.env_files.push(name.into_owned());
            }
        }
        Ok(())
    }

    fn read_ignored(
        mut input: impl BufRead,
        root: &Path,
        node: bool,
        builds: bool,
    ) -> io::Result<Self> {
        let mut files = Self::default();
        let mut count = 0;
        let mut buf = Vec::new();
        let mut directories = HashMap::new();
        loop {
            buf.clear();
            if input.read_until(0, &mut buf)? == 0 {
                break;
            }
            // -z gives literal, worktree-relative paths, including newlines.
            if buf.pop() != Some(0) || buf.is_empty() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let path = std::str::from_utf8(&buf).map_err(|_| io::ErrorKind::InvalidData)?;
            let name = path.rsplit('/').next().unwrap_or_default();
            if is_env(name) {
                files.env_files.push(path.to_owned());
            } else if !name.is_empty() {
                // Check ancestors from the root, once per directory. Never
                // accept a mere substring such as "target-backup" as proof.
                let artifact = path.match_indices('/').find_map(|(index, _)| {
                    let prefix = &path[..index];
                    let kind = directories.get(prefix).copied().unwrap_or_else(|| {
                        let kind = artifact_kind(&root.join(prefix), node, builds);
                        directories.insert(prefix.to_owned(), kind);
                        kind
                    });
                    kind.map(|kind| (kind, &path[index + 1..]))
                });
                if artifact.is_some_and(|(kind, rel)| generated_file(kind, rel, root, path)) {
                    continue;
                }
            }
            count += 1;
            files.first_ignored.get_or_insert_with(|| path.to_owned());
        }
        files.ignored_local_count = Some(count);
        Ok(files)
    }

    pub fn protection_reason(&self) -> Option<String> {
        let Some((modified, untracked)) = self.status else {
            return Some(
                tr(
                    "无法确认 Git 工作区状态，已保护",
                    "Could not verify Git status. Kept safe.",
                )
                .into(),
            );
        };
        if modified != 0 || untracked != 0 {
            return Some(if is_zh() {
                format!("有未提交改动（已修改 {modified}，未跟踪 {untracked}）")
            } else {
                format!("Uncommitted changes ({modified} modified, {untracked} untracked)")
            });
        }
        let Some(count) = self.ignored_local_count else {
            return Some(
                tr(
                    "无法完整核查 Git 忽略的文件，已保护",
                    "Could not verify all Git-ignored files. Kept safe.",
                )
                .into(),
            );
        };
        if let Some(path) = self.env_files.first() {
            let path = path.escape_debug();
            return Some(if is_zh() {
                format!("含本地配置文件（{path}），避免误删凭据")
            } else {
                format!("Contains a local env file ({path}). Kept safe.")
            });
        }
        self.first_ignored.as_ref().map(|path| {
            let path = path.escape_debug();
            if is_zh() {
                format!("有 {count} 个 Git 忽略的本地文件无法确认可重建（如 {path}），已保护")
            } else {
                format!("Cannot verify that {count} Git-ignored local file(s) can be rebuilt (e.g. {path}). Kept safe.")
            }
        })
    }
}

fn is_env(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == ".env"
        || (lower.starts_with(".env.")
            && !matches!(
                lower.as_str(),
                ".env.example" | ".env.sample" | ".env.template" | ".env.dist"
            ))
}

fn artifact_kind(dir: &Path, node: bool, builds: bool) -> Option<EnvKind> {
    let parent = dir.parent()?;
    let name = dir.file_name()?.to_str()?;
    let file = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_file());
    if !fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return None;
    }
    match name {
        "node_modules"
            if node
                && (file(&parent.join("package.json"))
                    || file(&dir.join(".package-lock.json"))
                    || file(&dir.join(".modules.yaml"))) =>
        {
            Some(EnvKind::NodeModules)
        }
        ".venv" | "venv" if is_valid_python_venv(dir) => Some(EnvKind::PythonVenv),
        "Pods" if builds && file(&parent.join("Podfile")) => Some(EnvKind::CocoaPods),
        "vendor" if builds && file(&parent.join("composer.json")) => Some(EnvKind::PhpVendor),
        "bundle"
            if builds && parent.ends_with("vendor") && file(&parent.parent()?.join("Gemfile")) =>
        {
            Some(EnvKind::RubyBundle)
        }
        _ if builds && outputs::is_build_output_name(dir) => outputs::verified(dir).map(|o| o.kind),
        _ if file(&dir.join("pyvenv.cfg")) => Some(EnvKind::PythonVenv),
        _ => None,
    }
}

fn generated_file(kind: EnvKind, rel: &str, root: &Path, path: &str) -> bool {
    let name = rel
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    // outputs::verified checks these databases as part of the tool's cache.
    if matches!(
        (kind, name.as_str()),
        (EnvKind::PythonCache, "cache.db")
            | (
                EnvKind::SwiftBuild | EnvKind::XcodeBuild,
                "build.db" | "build.db-wal" | "build.db-shm"
            )
    ) {
        return true;
    }
    // Keep local databases and credentials even inside an output tree.
    if matches!(
        name.as_str(),
        ".envrc" | ".netrc" | ".npmrc" | ".pypirc" | "id_rsa" | "id_ed25519"
    ) || (name.ends_with(".pem") && !rel.ends_with("/certifi/cacert.pem"))
    {
        return false;
    }
    let base = name
        .strip_suffix("-wal")
        .or_else(|| name.strip_suffix("-shm"))
        .or_else(|| name.strip_suffix("-journal"))
        .unwrap_or(&name);
    if [
        ".db", ".sqlite", ".sqlite3", ".sql", ".dump", ".bak", ".key", ".p12", ".pfx", ".kdbx",
        ".jks",
    ]
    .iter()
    .any(|suffix| base.ends_with(suffix))
    {
        return false;
    }
    let first = rel.split('/').next().unwrap_or_default();
    match kind {
        EnvKind::RustTarget => cargo_output(rel),
        EnvKind::PythonVenv => matches!(
            first,
            "pyvenv.cfg"
                | ".gitignore"
                | "CACHEDIR.TAG"
                | ".lock"
                | ".Python"
                | "bin"
                | "Scripts"
                | "include"
                | "Include"
                | "lib"
                | "lib64"
                | "Lib"
                | "share"
                | "etc"
        ),
        EnvKind::NodeModules => {
            rel.contains('/')
                || matches!(
                    first,
                    ".package-lock.json"
                        | ".modules.yaml"
                        | ".pnpm-workspace-state-v1.json"
                        | ".yarn-integrity"
                )
                || fs::symlink_metadata(root.join(path)).is_ok_and(|m| m.is_symlink())
        }
        EnvKind::JavaBuild => {
            rel.contains('/')
                || matches!(
                    name.rsplit('.').next(),
                    Some("jar" | "war" | "ear" | "class")
                )
        }
        EnvKind::CocoaPods => rel.contains('/') || rel == "Manifest.lock",
        EnvKind::PhpVendor => rel.contains('/') || rel == "autoload.php",
        EnvKind::RubyBundle => rel.starts_with("ruby/"),
        _ => kind.is_build_artifact(),
    }
}

// Cargo.toml identifies target/, but user-created directories and loose notes
// alongside binaries are not Cargo output.
fn cargo_output(rel: &str) -> bool {
    let Some((top, rest)) = rel.split_once('/') else {
        return matches!(
            rel,
            ".rustc_info.json" | ".rustdoc_fingerprint.json" | "CACHEDIR.TAG"
        );
    };
    if matches!(top, "doc" | "package" | "tmp" | "criterion" | "nextest")
        || (top.starts_with("flycheck") && matches!(rest, "stdout" | "stderr"))
    {
        return true;
    }
    // Cross-compilation adds a target triple before the profile directory.
    let file = rest
        .strip_prefix("debug/")
        .or_else(|| rest.strip_prefix("release/"))
        .unwrap_or(rest);
    if let Some((dir, _)) = file.split_once('/') {
        return matches!(
            dir,
            "deps" | "incremental" | "build" | "examples" | ".fingerprint"
        ) || dir.ends_with(".dSYM");
    }
    if file == ".cargo-lock" {
        return true;
    }
    if file == rest && !matches!(top, "debug" | "release") {
        return false;
    }
    // Unix binaries often have no extension.
    const EXTENSIONS: &[&str] = &[
        "d", "o", "a", "so", "dylib", "rlib", "rmeta", "exe", "dll", "lib", "exp", "pdb", "wasm",
        "bin",
    ];
    file.rsplit_once('.')
        .is_none_or(|(_, ext)| EXTENSIONS.contains(&ext))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignored_listing_uses_nul_boundaries_and_rejects_incomplete_records() {
        let parse = |bytes: &[u8]| LocalFiles::read_ignored(bytes, Path::new("."), true, true);
        let files = parse(b"note\nwith newline\0.env.local\0").unwrap();
        assert_eq!(files.ignored_local_count, Some(2));
        assert_eq!(files.first_ignored.as_deref(), Some("note\nwith newline"));
        assert_eq!(files.env_files, [".env.local"]);
        for invalid in [
            b"partial".as_slice(),
            b"valid\0incomplete",
            b"\xff\0",
            b"\0",
        ] {
            assert!(parse(invalid).is_err());
        }
    }
}
