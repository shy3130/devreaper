use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

#[derive(Debug, Clone, Copy, Default)]
pub struct DirSize {
    pub bytes: u64,
    pub file_count: u64,
    pub latest_mtime: Option<SystemTime>,
}

/// 用于守护进程避免重复遍历未变动目录的轻量体积缓存
#[derive(Debug, Default)]
pub struct SizeCache {
    entries: HashMap<PathBuf, (SystemTime, DirSize)>,
    session_revisions: HashMap<PathBuf, i64>,
}

impl SizeCache {
    pub fn measure(&mut self, path: &Path) -> DirSize {
        let mtime = fs::symlink_metadata(path)
            .ok()
            .and_then(|m| m.modified().ok());
        if let Some(mt) = mtime
            && let Some((cached_mt, cached_size)) = self.entries.get(path)
            && *cached_mt == mt
        {
            return *cached_size;
        }
        let measured = measure_path(path);
        if let Some(mt) = mtime {
            self.entries.insert(path.to_path_buf(), (mt, measured));
        }
        measured
    }

    /// Nested writes can leave a directory's own mtime unchanged.
    pub(crate) fn refresh_session_path(&mut self, path: &Path, revision: i64, force: bool) {
        let previous = self.session_revisions.insert(path.to_owned(), revision);
        if force || previous != Some(revision) {
            self.invalidate(path);
        }
    }

    pub(super) fn invalidate(&mut self, path: &Path) {
        self.entries.remove(path);
    }

    pub fn retain_existing(&mut self, active: &HashSet<PathBuf>) {
        self.entries.retain(|k, _| active.contains(k));
        self.session_revisions.retain(|k, _| active.contains(k));
    }

    /// 批量并行测算：未变动目录（mtime 一致）直接 0 I/O 命中缓存，仅对新增或变动目录用 rayon 并行遍历
    pub fn measure_batch_parallel(&mut self, paths: &[PathBuf]) -> HashMap<PathBuf, DirSize> {
        let mut results: HashMap<PathBuf, DirSize> = HashMap::with_capacity(paths.len());
        let mut misses: Vec<(PathBuf, Option<SystemTime>)> = Vec::new();

        for p in paths {
            let mtime = fs::symlink_metadata(p).ok().and_then(|m| m.modified().ok());
            if let Some(mt) = mtime
                && let Some((cached_mt, cached_size)) = self.entries.get(p)
                && *cached_mt == mt
            {
                results.insert(p.clone(), *cached_size);
                continue;
            }
            misses.push((p.clone(), mtime));
        }

        if !misses.is_empty() {
            let measured: Vec<(PathBuf, Option<SystemTime>, DirSize)> = misses
                .into_par_iter()
                .map(|(p, mt)| {
                    let sz = measure_path(&p);
                    (p, mt, sz)
                })
                .collect();

            for (p, mt, sz) in measured {
                if let Some(m) = mt {
                    self.entries.insert(p.clone(), (m, sz));
                }
                results.insert(p, sz);
            }
        }

        results
    }
}

/// 高速无锁迭代目录算大小（外层通过 rayon 多核并行，彻底避免嵌套线程池死锁；
/// 按 512B 实际磁盘块计，对齐 macOS `du`，硬链接自动去重，绝不跟随符号链接）
pub fn measure_path(path: &Path) -> DirSize {
    walk_size(path, WalkMode::Inventory, None, |_, _| true).unwrap_or_default()
}

/// A partial inventory cannot authorize expiry of unarchived scratch.
pub(crate) fn measure_scratch(path: &Path) -> std::io::Result<DirSize> {
    walk_size(path, WalkMode::Strict, None, |_, _| true)
}

/// The sidebar only needs a yes/no answer. Use the same allocated-byte
/// rules as the inventory, stopping at the first file that occupies space.
pub(crate) fn has_allocated_bytes(path: &Path) -> bool {
    walk_size(path, WalkMode::AnyBytes, None, |_, _| true).is_ok_and(|s| s.bytes > 0)
}

/// Cache cleanup compares two fresh reads with identical eligibility rules.
/// An unreadable directory must never look like a successful deletion.
pub(super) fn measure_cache_files(
    root: &Path,
    include: impl Fn(&Path, bool) -> bool,
) -> std::io::Result<DirSize> {
    walk_size(root, WalkMode::Strict, None, include)
}

/// Fresh, bounded measurement for command deltas. A missing path has a
/// baseline of zero. A partial read, symlink or timeout is not a baseline.
pub(crate) fn measure_growth_bytes(path: &Path, deadline: Instant) -> Option<u64> {
    if Instant::now() >= deadline {
        return None;
    }
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(0),
        Ok(m) if m.is_dir() => walk_size(path, WalkMode::Strict, Some(deadline), |_, _| true).ok().map(|s| s.bytes),
        Ok(m) if m.is_file() => {
            #[cfg(unix)]
            if m.nlink() > 1 {
                return Some(0);
            }
            Some(allocated_bytes(&m))
        }
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WalkMode {
    Inventory,
    AnyBytes,
    Strict,
}

fn walk_size(
    path: &Path,
    mode: WalkMode,
    deadline: Option<Instant>,
    include: impl Fn(&Path, bool) -> bool,
) -> std::io::Result<DirSize> {
    let strict = mode == WalkMode::Strict;
    let root_meta = fs::symlink_metadata(path)?;
    if strict && !root_meta.is_dir() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    if root_meta.file_type().is_symlink() || root_meta.is_file() {
        return Ok(DirSize {
            bytes: allocated_bytes(&root_meta),
            file_count: 1,
            latest_mtime: root_meta.modified().ok(),
        });
    }

    if !root_meta.is_dir() {
        return Ok(DirSize::default());
    }

    let mut total_bytes: u64 = 0;
    let mut file_count: u64 = 0;
    let mut latest_mtime: Option<SystemTime> = root_meta.modified().ok();
    // 仅对硬链接数 > 1 的文件做 (dev, ino) 去重，兼顾 uv/pnpm 硬链接准确度与极低内存开销
    #[cfg(unix)]
    let mut seen_hardlinks: HashMap<(u64, u64), u64> = HashMap::new();
    let mut stack: Vec<PathBuf> = vec![path.to_path_buf()];

    let mut ops = 0usize;
    'walk: while let Some(dir) = stack.pop() {
        if deadline.is_some_and(|end| Instant::now() >= end) {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        let rd = match fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(err) if strict => return Err(err),
            Err(_) => continue,
        };
        for entry in rd {
            ops += 1;
            if ops & 127 == 0 && deadline.is_some_and(|end| Instant::now() >= end) {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            let entry_path = match entry {
                Ok(entry) => entry.path(),
                Err(err) if strict => return Err(err),
                Err(_) => continue,
            };
            let meta = match fs::symlink_metadata(&entry_path) {
                Ok(meta) => meta,
                Err(err) if strict && (deadline.is_some() || err.kind() != std::io::ErrorKind::NotFound) => {
                    return Err(err);
                }
                Err(_) => continue,
            };
            let ft = meta.file_type();
            if ft.is_symlink()
                || (strict && !include(entry_path.strip_prefix(path).unwrap(), ft.is_dir()))
            {
                continue;
            }
            if let Ok(mt) = meta.modified()
                && latest_mtime.is_none_or(|cur| mt > cur)
            {
                latest_mtime = Some(mt);
            }
            if ft.is_dir() {
                stack.push(entry_path);
            } else if ft.is_file() {
                file_count += 1;
                #[cfg(unix)]
                if meta.nlink() > 1 {
                    let key = (meta.dev(), meta.ino());
                    // Inventory counts a shared file once. For eligible bytes,
                    // count it only if every link is inside the cleanup scope.
                    let count = seen_hardlinks.entry(key).or_default();
                    *count += 1;
                    let required = if strict { meta.nlink() } else { 1 };
                    if *count != required {
                        continue;
                    }
                }
                total_bytes = total_bytes.saturating_add(allocated_bytes(&meta));
                if mode == WalkMode::AnyBytes && total_bytes > 0 {
                    break 'walk;
                }
            }
        }
    }

    Ok(DirSize {
        bytes: total_bytes,
        file_count,
        latest_mtime,
    })
}

/// 带时间预算的快速目录测算（专供同步 Hook 路径：超时返回 None，绝不阻塞 Agent 循环）
pub fn measure_path_with_budget(path: &Path, deadline: Instant) -> Option<DirSize> {
    walk_with_budget(path, deadline, |_| {})
}

/// Track a union during the existing bounded walks, independently of each
/// directory's ledger size. A cached size cannot tell us which files overlap.
#[derive(Default)]
pub(crate) struct SizeUnion {
    #[cfg(unix)]
    files: HashSet<(u64, u64)>,
    roots: HashSet<PathBuf>,
    bytes: u64,
    incomplete: bool,
}

impl SizeUnion {
    pub fn measure(&mut self, path: &Path, deadline: Instant) -> Option<DirSize> {
        let size = walk_with_budget(path, deadline, |file| match file {
            #[cfg(unix)]
            Some(meta) if self.files.insert((meta.dev(), meta.ino())) => {
                self.bytes = self.bytes.saturating_add(allocated_bytes(meta));
            }
            Some(_) => {}
            None => self.incomplete = true,
        });
        if size.is_none_or(|s| s.bytes == 0) {
            self.incomplete = true;
        }
        self.roots.insert(path.to_owned());
        size
    }

    pub fn total_for<'a>(&self, mut paths: impl ExactSizeIterator<Item = &'a Path>) -> Option<u64> {
        // Without stable file identities (or a complete fresh walk), show counts only.
        (!self.incomplete
            && self.bytes > 0
            && paths.len() == self.roots.len()
            && paths.all(|path| self.roots.contains(path)))
        .then_some(self.bytes)
    }
}

// Notify the optional aggregate of each counted file, or None on an incomplete read.
fn walk_with_budget(
    path: &Path,
    deadline: Instant,
    mut record: impl FnMut(Option<&fs::Metadata>),
) -> Option<DirSize> {
    if Instant::now() >= deadline {
        return None;
    }
    let Ok(root_meta) = fs::symlink_metadata(path) else {
        return Some(DirSize::default());
    };
    if root_meta.file_type().is_symlink() || root_meta.is_file() {
        record(Some(&root_meta));
        return Some(DirSize {
            bytes: allocated_bytes(&root_meta),
            file_count: 1,
            latest_mtime: root_meta.modified().ok(),
        });
    }
    if !root_meta.is_dir() {
        return Some(DirSize::default());
    }

    let mut total_bytes: u64 = 0;
    let mut file_count: u64 = 0;
    let mut latest_mtime: Option<SystemTime> = root_meta.modified().ok();
    #[cfg(unix)]
    let mut seen_hardlinks: HashSet<(u64, u64)> = HashSet::new();
    let mut stack: Vec<PathBuf> = vec![path.to_path_buf()];
    let mut ops: u32 = 0;

    while let Some(dir) = stack.pop() {
        if ops & 0x3f == 0 && Instant::now() >= deadline {
            return None;
        }
        let Ok(rd) = fs::read_dir(&dir) else {
            record(None);
            continue;
        };
        for entry in rd {
            let Ok(entry) = entry else {
                record(None);
                continue;
            };
            ops = ops.wrapping_add(1);
            if ops & 0x7f == 0 && Instant::now() >= deadline {
                return None;
            }
            let entry_path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&entry_path) else {
                record(None);
                continue;
            };
            let ft = meta.file_type();
            if ft.is_symlink() {
                continue;
            }
            if let Ok(mt) = meta.modified()
                && latest_mtime.is_none_or(|cur| mt > cur)
            {
                latest_mtime = Some(mt);
            }
            if ft.is_dir() {
                stack.push(entry_path);
            } else if ft.is_file() {
                file_count += 1;
                #[cfg(unix)]
                if meta.nlink() > 1 {
                    let key = (meta.dev(), meta.ino());
                    if !seen_hardlinks.insert(key) {
                        continue;
                    }
                }
                record(Some(&meta));
                total_bytes = total_bytes.saturating_add(allocated_bytes(&meta));
            }
        }
    }

    Some(DirSize {
        bytes: total_bytes,
        file_count,
        latest_mtime,
    })
}

fn allocated_bytes(meta: &fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        // A fully sparse virtual disk has a logical length but zero allocated blocks.
        meta.blocks().saturating_mul(512)
    }
    #[cfg(not(unix))]
    {
        meta.len()
    }
}
