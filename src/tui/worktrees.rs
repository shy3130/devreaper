use crate::config::Config;
use crate::i18n::tr;
use crate::scanner::storage::{StorageEntry, StorageReport, StorageScanOptions, scan_heavy_storage};
use crate::scanner::worktrees::{WorktreeEntry, WorktreeReport, WorktreeScanOptions, scan_worktrees};
use std::thread::{self, JoinHandle};

#[derive(Default)]
pub(super) struct WorktreeList {
    pub cursor: usize,
    pub query: String,
    pub data: Option<Result<WorktreeReport, String>>,
    pending: Option<JoinHandle<WorktreeReport>>,
    loaded: bool,
}

impl WorktreeList {
    pub fn request_refresh(&mut self) {
        self.loaded = false;
    }

    pub fn is_loading(&self) -> bool {
        self.pending.is_some()
    }

    pub fn poll(&mut self, config: &Config) {
        if let Some(job) = &self.pending {
            if !job.is_finished() {
                return;
            }
            let selected = self
                .selected()
                .map(|w| (w.main_repo.clone(), w.name.clone()));
            self.data = Some(
                self.pending
                    .take()
                    .unwrap()
                    .join()
                    .map_err(|_| tr("读取 Git Worktree 失败", "Failed to audit worktrees").into()),
            );
            let idx = self
                .visible()
                .position(|w| Some((w.main_repo.clone(), w.name.clone())) == selected);
            self.cursor = idx.unwrap_or(0);
            self.loaded = true;
        } else if !self.loaded {
            let cfg = config.clone();
            self.pending = Some(thread::spawn(move || {
                scan_worktrees(&cfg, &WorktreeScanOptions::default())
            }));
        }
    }

    pub fn report(&self) -> Option<&WorktreeReport> {
        self.data.as_ref().and_then(|r| r.as_ref().ok())
    }

    pub fn visible(&self) -> impl Iterator<Item = &WorktreeEntry> {
        let q = self.query.trim().to_lowercase();
        self.report()
            .into_iter()
            .flat_map(|r| r.worktrees.iter())
            .filter(move |w| {
                q.is_empty()
                    || w.repo_name.to_lowercase().contains(&q)
                    || w.name.to_lowercase().contains(&q)
                    || w.short_path.to_lowercase().contains(&q)
                    || w.branch
                        .as_ref()
                        .is_some_and(|b| b.to_lowercase().contains(&q))
                    || w.reason.to_lowercase().contains(&q)
            })
    }

    pub fn selected(&self) -> Option<&WorktreeEntry> {
        self.visible().nth(self.cursor)
    }
}

#[derive(Default)]
pub(super) struct StorageList {
    pub cursor: usize,
    pub query: String,
    pub include_docker: bool,
    pub data: Option<Result<StorageReport, String>>,
    pending: Option<JoinHandle<StorageReport>>,
    loaded: bool,
}

impl StorageList {
    pub fn request_refresh(&mut self) {
        self.loaded = false;
    }

    pub fn toggle_docker_probe(&mut self) {
        self.include_docker = !self.include_docker;
        self.loaded = false;
    }

    pub fn is_loading(&self) -> bool {
        self.pending.is_some()
    }

    pub fn poll(&mut self) {
        if let Some(job) = &self.pending {
            if !job.is_finished() {
                return;
            }
            let selected = self.selected().map(|e| e.id.clone());
            self.data = Some(
                self.pending
                    .take()
                    .unwrap()
                    .join()
                    .map_err(|_| tr("读取重型资产失败", "Failed to inspect storage").into()),
            );
            let idx = self.visible().position(|e| Some(e.id.clone()) == selected);
            self.cursor = idx.unwrap_or(0);
            self.loaded = true;
        } else if !self.loaded {
            let include_docker = self.include_docker;
            self.pending = Some(thread::spawn(move || {
                scan_heavy_storage(StorageScanOptions {
                    include_docker,
                    ..Default::default()
                })
            }));
        }
    }

    pub fn report(&self) -> Option<&StorageReport> {
        self.data.as_ref().and_then(|r| r.as_ref().ok())
    }

    pub fn visible(&self) -> impl Iterator<Item = &StorageEntry> {
        let q = self.query.trim().to_lowercase();
        self.report()
            .into_iter()
            .flat_map(|r| r.entries.iter())
            .filter(move |e| {
                q.is_empty()
                    || e.name.to_lowercase().contains(&q)
                    || e.short_path.to_lowercase().contains(&q)
                    || e.manage_hint.to_lowercase().contains(&q)
                    || e.top_items
                        .iter()
                        .any(|c| c.name.to_lowercase().contains(&q))
            })
    }

    pub fn selected(&self) -> Option<&StorageEntry> {
        self.visible().nth(self.cursor)
    }
}
