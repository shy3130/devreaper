use chrono::{Duration, Utc};
use devreaper::analyzer::analyze_envs;
use devreaper::cleaner::executor::execute_plan_with_audit;
use devreaper::cleaner::{QuarantineStore, backup_python_deps, plan_from_envs, validate_safe_target};
use devreaper::config::{Config, home_dir};
use devreaper::domain::{
    AuditAction, CacheEntry, CleanItem, CleanMode, CleanTargetKind, DiskUsage, EnvEntry, EnvKind,
    EnvStatus, ProcessHit, QuarantineItem, ReconstructInfo, RuntimeCategory, ScanReport,
    SystemRuntime, TmpDisposition, TmpEntry, TmpGroup, TmpRoot,
};
use devreaper::guard::history::ActivityLedger;
use devreaper::i18n::{Lang, set_lang};
use devreaper::platform::open_files::OpenFileSnapshot;
use devreaper::platform::process::{ProcessSnapshot, ScheduledTaskIndex, signal_process};
use devreaper::scanner::env_detector::{discover_all_envs, run_cache_clean_cmd_with_timeout};
use devreaper::scanner::runtime_detector::scan_system_runtimes;
use devreaper::scanner::size::SizeCache;
use devreaper::tui::state::{AppState, EnvFilter, ModalState, SidebarAction, Tab};
use devreaper::tui::views::render_app;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use std::fs;
#[cfg(unix)]
use std::fs::OpenOptions;
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::os::unix::fs::symlink;
#[cfg(unix)]
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::time::{Duration as StdDuration, Instant};
use tempfile::TempDir;

#[test]
fn safety_guardrails_block_dangerous_paths() {
    let cfg = Config::default();

    // 绝对禁区（覆盖 macOS / Linux / Windows 根、系统与临时根）
    assert!(validate_safe_target(Path::new("/"), &cfg).is_err());
    assert!(validate_safe_target(Path::new("/Users"), &cfg).is_err());
    assert!(validate_safe_target(Path::new("/home"), &cfg).is_err());
    assert!(validate_safe_target(Path::new("/tmp"), &cfg).is_err());
    assert!(validate_safe_target(Path::new("/private/tmp"), &cfg).is_err());
    assert!(validate_safe_target(&devreaper::platform::system_tmp_path(), &cfg).is_err());
    assert!(validate_safe_target(&home_dir(), &cfg).is_err());
    assert!(validate_safe_target(Path::new("relative/path"), &cfg).is_err());

    #[cfg(windows)]
    {
        assert!(validate_safe_target(Path::new(r"C:\"), &cfg).is_err());
        assert!(validate_safe_target(Path::new(r"C:\Windows"), &cfg).is_err());
    }

    #[cfg(unix)]
    {
        // 符号链接逃逸防护
        let tmp = TempDir::new().unwrap();
        let real_dir = tmp.path().join("real_target");
        fs::create_dir(&real_dir).unwrap();
        let link_path = tmp.path().join("sneaky_link");
        symlink(&real_dir, &link_path).unwrap();
        assert!(validate_safe_target(&link_path, &cfg).is_err());

        // Unix Socket 防护
        let sock_path = tmp.path().join("service.sock");
        let _listener = UnixListener::bind(&sock_path).unwrap();
        assert!(validate_safe_target(&sock_path, &cfg).is_err());
    }
}

#[test]
fn detects_broken_venv_exports_deps_and_cleans_safely() {
    let sandbox = TempDir::new().unwrap();
    let project = sandbox.path().join("demo-quant");
    let venv = project.join(".venv");
    let dist_info = venv.join("lib/python3.11/site-packages/numpy-2.1.0.dist-info");
    fs::create_dir_all(&dist_info).unwrap();

    // 写入指向不存在基础 Python 的 pyvenv.cfg，模拟损坏环境
    fs::write(
        venv.join("pyvenv.cfg"),
        "home = /opt/definitely-not-installed-python-3.9/bin\nversion = 3.9.18\n",
    )
    .unwrap();
    fs::write(
        dist_info.join("METADATA"),
        "Metadata-Version: 2.1\nName: numpy\nVersion: 2.1.0\n",
    )
    .unwrap();

    let mut cfg = Config::default();
    cfg.scan.project_roots = vec![sandbox.path().display().to_string()];
    cfg.scan.scan_home_wide = false;

    let raw = discover_all_envs(&cfg);
    assert_eq!(raw.len(), 1);

    let analyzed = analyze_envs(
        raw,
        &cfg,
        &ProcessSnapshot::default(),
        &OpenFileSnapshot::default(),
        &ScheduledTaskIndex::default(),
        &ActivityLedger::default(),
        Utc::now(),
    );
    assert_eq!(analyzed.len(), 1);
    assert_eq!(analyzed[0].status, EnvStatus::OrphanOrBroken);
    assert!(!analyzed[0].reconstruct.has_manifest);

    // 验证纯 Rust 依赖备份（无需启动损坏的 Python）
    let backup_dir = sandbox.path().join("backups");
    let exported = backup_python_deps(&venv, &backup_dir, "demo-quant/.venv")
        .unwrap()
        .expect("should export requirements.txt");
    let content = fs::read_to_string(&exported).unwrap();
    assert!(content.contains("numpy==2.1.0"));

    // 验证安全清理（含竞态保护窗 = 60s 时，刚建的目录应被跳过）
    let env_refs: Vec<_> = analyzed.iter().collect();
    let plan = plan_from_envs(&env_refs, CleanMode::Permanent, false, &cfg);
    assert_eq!(plan.items.len(), 1);
    let skipped_outcome =
        execute_plan_with_audit(&plan, AuditAction::ManualClean, &cfg, 60, false);
    assert_eq!(skipped_outcome.skipped_runtime, 1);
    assert!(venv.exists());

    // 竞态窗设为 0 时正常清理
    let cleaned = execute_plan_with_audit(&plan, AuditAction::ManualClean, &cfg, 0, false);
    assert_eq!(cleaned.succeeded, 1);
    assert!(!venv.exists());
}

#[test]
fn tui_renders_all_tabs_and_modals_without_panic() {
    fn screen_text(term: &Terminal<TestBackend>) -> String {
        term.backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect()
    }

    let cfg = Config::default();
    let backend = TestBackend::new(120, 36);
    let mut terminal = Terminal::new(backend).unwrap();

    for lang in [Lang::ZhCn, Lang::En] {
        set_lang(lang);
        let mut state = AppState::new(cfg.clone());
        assert_eq!(state.all_disks_selected(), state.live_disks.len() > 1);
        // 先验证初始扫描流光页与动效帧步进无崩溃
        for _ in 0..5 {
            state.tick_animations();
            terminal.draw(|f| render_app(f, &mut state)).unwrap();
            assert_eq!(state.hits.tab_rects.len(), Tab::ALL.len());
            assert!(state.hits.lang_rect.is_some());
            assert!(state.hits.help_rect.is_some());
        }
        // 模拟多磁盘场景渲染（系统盘 + 外接 SSD），确认无越界/崩溃
        state.apply_scan_report(ScanReport {
            generated_at: Utc::now(),
            duration_ms: 120,
            disks: vec![
                DiskUsage {
                    name: "Macintosh HD".into(),
                    mount_point: "/".into(),
                    dev_id: 1,
                    total_bytes: 500 * 1024 * 1024 * 1024,
                    used_bytes: 450 * 1024 * 1024 * 1024,
                    available_bytes: 50 * 1024 * 1024 * 1024,
                    is_primary: true,
                },
                DiskUsage {
                    name: "WorkSSD".into(),
                    mount_point: "/Volumes/WorkSSD".into(),
                    dev_id: 2,
                    total_bytes: 2000 * 1024 * 1024 * 1024,
                    used_bytes: 800 * 1024 * 1024 * 1024,
                    available_bytes: 1200 * 1024 * 1024 * 1024,
                    is_primary: false,
                },
            ],
            runtimes: vec![SystemRuntime {
                id: "rt1".into(),
                category: RuntimeCategory::Python,
                name: "Python 3.12 (uv)".into(),
                manager: "uv".into(),
                version: "3.12.15".into(),
                path: "/Users/test/.local/share/uv/python/3.12".into(),
                dev_id: 1,
                size_bytes: 80 * 1024 * 1024,
                used_by_envs: vec!["demo/.venv".into()],
                note: "official runtime".into(),
            }],
            envs: vec![
                EnvEntry {
                    id: "e1".into(),
                    kind: EnvKind::UvEnv,
                    name: "tick-stock-panel/backend/.venv".into(),
                    path: "/Users/test/Project/tick-stock-panel/backend/.venv".into(),
                    project_dir: Some("/Users/test/Project/tick-stock-panel/backend".into()),
                    dev_id: 1,
                    size_bytes: 1_556_925_644,
                    file_count: 21963,
                    status: EnvStatus::Running,
                    reasons: vec!["Held by 3 running process(es)".into()],
                    active_pids: vec![
                        ProcessHit {
                            pid: 84450,
                            name: "python".into(),
                            cmd: "/Users/test/Project/tick-stock-panel/backend/.venv/bin/python -m uvicorn app:main".into(),
                            rss_bytes: 1_546_188_226,
                            paused: false,
                        },
                        ProcessHit {
                            pid: 86807,
                            name: "python".into(),
                            cmd: "/Users/test/Project/tick-stock-panel/backend/.venv/bin/python worker.py".into(),
                            rss_bytes: 2_516_582,
                            paused: false,
                        },
                    ],
                    scheduled_refs: Vec::new(),
                    last_active_at: Some(Utc::now() - Duration::minutes(5)),
                    reconstruct: ReconstructInfo {
                        has_manifest: true,
                        manifest_files: vec!["pyproject.toml".into(), "uv.lock".into()],
                    },
                },
                EnvEntry {
                    id: "e2".into(),
                    kind: EnvKind::NodeModules,
                    name: "Unis/weknora-new-archive-20261016/frontend/node_modules".into(),
                    path: "/Users/test/Unis/weknora-new-archive-20261016/frontend/node_modules".into(),
                    project_dir: Some("/Users/test/Unis/weknora-new-archive-20261016/frontend".into()),
                    dev_id: 1,
                    size_bytes: 793_981_747,
                    file_count: 44574,
                    status: EnvStatus::Stale,
                    reasons: vec!["Inactive for >60 days".into()],
                    active_pids: Vec::new(),
                    scheduled_refs: Vec::new(),
                    last_active_at: Some(Utc::now() - Duration::days(60)),
                    reconstruct: ReconstructInfo {
                        has_manifest: true,
                        manifest_files: vec!["package.json".into(), "package-lock.json".into()],
                    },
                },
            ],
            caches: vec![
                CacheEntry {
                    category: devreaper::domain::CacheCategory::Development,
                    cleanable_bytes: 4_509_715_660,
                    id: "c1".into(),
                    name: "uv cache".into(),
                    path: "/Users/test/.cache/uv".into(),
                    dev_id: 1,
                    size_bytes: 4_509_715_660,
                    file_count: 34200,
                    clean_hint: "uv cache prune".into(),
                    clean_cmd: Some(vec!["uv".into(), "cache".into(), "prune".into()]),
                },
                CacheEntry {
                    category: devreaper::domain::CacheCategory::DockerEstimate,
                    cleanable_bytes: 3_328_599_654,
                    id: "c2".into(),
                    name: "Docker build cache".into(),
                    path: "docker://build-cache".into(),
                    dev_id: 1,
                    size_bytes: 3_328_599_654,
                    file_count: 1,
                    clean_hint: "docker builder prune -f".into(),
                    clean_cmd: Some(vec!["docker".into(), "builder".into(), "prune".into(), "-f".into()]),
                },
                CacheEntry {
                    category: devreaper::domain::CacheCategory::Container,
                    cleanable_bytes: 0,
                    id: "vm".into(),
                    name: "Colima".into(),
                    path: "/Users/test/.colima".into(),
                    dev_id: 1,
                    size_bytes: 20_000_000_000,
                    file_count: 1,
                    clean_hint: "Manage in Colima".into(),
                    clean_cmd: None,
                },
            ],
            tmp_groups: vec![TmpGroup {
                group_key: "a-share-backtest".into(),
                root: TmpRoot::PrivateTmp,
                dev_id: 1,
                entries: vec![TmpEntry {
                    id: "t1".into(),
                    name: "a-share-backtest-20261215-01".into(),
                    path: "/tmp/a-share-backtest-20261215-01".into(),
                    root: TmpRoot::PrivateTmp,
                    group_key: "a-share-backtest".into(),
                    dev_id: 1,
                    size_bytes: 891_289_600,
                    file_count: 312,
                    modified_at: Some(Utc::now() - Duration::hours(18)),
                    disposition: TmpDisposition::Reclaimable,
                    reason: "older than latest 2 kept runs".into(),
                    active_pids: Vec::new(),
                    active_procs: Vec::new(),
                }],
                total_bytes: 891_289_600,
                reclaimable_bytes: 891_289_600,
                reclaimable_count: 1,
                locked_count: 0,
                item_count: 1,
                latest_modified_at: Some(Utc::now() - Duration::hours(18)),
            }],
            tmp_protected_count: 10,
            tmp_last_24h_bytes: 891_289_600,
        });
        // Exercise the single-volume views independently of the host's mount count.
        state.select_disk(0);
        state.quarantine_items = vec![QuarantineItem {
            id: "20261215-demo-1".into(),
            kind: CleanTargetKind::Env,
            name: "demo/.venv".into(),
            original_path: "/tmp/demo/.venv".into(),
            payload_path: "/tmp/vault/20261215-demo-1".into(),
            dev_id: 1,
            size_bytes: 50 * 1024 * 1024,
            reason: "stale env".into(),
            quarantined_at: Utc::now(),
            expires_at: Utc::now() + Duration::hours(24),
        }];
        state.set_toast("Animation & toast countdown test", false);
        for tab in Tab::ALL {
            state.tab = tab;
            state.on_tab_switched();
            for _ in 0..4 {
                state.tick_animations();
                terminal.draw(|f| render_app(f, &mut state)).unwrap();
            }
            assert_eq!(state.hits.tab_rects.len(), Tab::ALL.len());
            assert!(state.hits.help_rect.is_some());
            if tab == Tab::Overview {
                assert!(state.hits.overview_targets.len() >= 6);
                use devreaper::tui::state::OverviewTarget;
                let disks: Vec<_> = state
                    .hits
                    .overview_targets
                    .iter()
                    .filter_map(|(target, r)| {
                        if let OverviewTarget::SelectDisk(i) = target {
                            Some((*i, *r))
                        } else {
                            None
                        }
                    })
                    .collect();
                assert_eq!(disks.len(), 3);
                // Left to right: All, system volume, external volume.
                assert_eq!((disks[0].0, disks[1].0, disks[2].0), (2, 0, 1));
                assert!(disks.windows(2).all(|pair| pair[0].1.right() < pair[1].1.x));
            }
            if tab == Tab::Envs {
                assert_eq!(state.hits.env_filter_rects.len(), 5);
                assert!(state.hits.search_rect.is_some());
                assert!(!state.hits.detail_action_rects.is_empty());
            }
            if tab == Tab::Caches {
                use devreaper::tui::state::DetailAction;
                let report = state.report.as_ref().unwrap();
                assert_eq!(report.total_cache_bytes(), 4_509_715_660);
                assert_eq!(report.cache_bytes_on_dev(1), 4_509_715_660);
                assert_eq!(report.cleanable_cache_bytes(), 4_509_715_660);
                assert_eq!(state.visible_caches().count(), 1);
                assert_eq!(state.selected_cache().unwrap().id, "c1");
                assert!(state.hits.detail_action_rects.iter().any(|(action, _)| *action == DetailAction::CleanCache));
                // Even reports created before the change must not enable Docker cleanup.
                assert!(!report.caches[1].is_cleanable());
                assert!(!report.caches[2].is_cleanable());
            }
            if tab == Tab::Guard {
                assert_eq!(state.hits.guard_service_rects.len(), 2);
                assert_eq!(state.hits.guard_action_rects.len(), 4);
            }
        }
        // 也验证紧凑终端（110x28 与 96x28）下的响应渲染，设置 DEVREAPER_DUMP_UI=1 时可打印布局预览
        let mut compact_term = Terminal::new(TestBackend::new(110, 28)).unwrap();
        for _ in 0..30 {
            state.tick_animations();
        }
        state.toast = None;
        state.guard_status.running = true;
        for tab in Tab::ALL {
            state.tab = tab;
            compact_term.draw(|f| render_app(f, &mut state)).unwrap();
            if tab == Tab::Overview && lang == Lang::En {
                let text: String = compact_term
                    .backend()
                    .buffer()
                    .content()
                    .iter()
                    .map(|cell| cell.symbol())
                    .collect();
                for label in ["GiB Vault", "1 running", "Limit ", "1-6/Click"] {
                    assert!(text.contains(label), "Missing English overview label {label}");
                }
            }
            if lang == Lang::ZhCn && std::env::var("DEVREAPER_DUMP_UI").is_ok() {
                println!("\n=== TAB {:?} (110x28) ===", tab);
                let buf = compact_term.backend().buffer();
                for y in 0..28u16 {
                    let mut row = String::new();
                    for x in 0..110u16 {
                        row.push_str(buf.cell((x, y)).map(|c| c.symbol()).unwrap_or(" "));
                    }
                    println!("{:02}|{}", y, row.trim_end());
                }
            }
        }
        let mut narrow_term = Terminal::new(TestBackend::new(96, 28)).unwrap();
        for tab in Tab::ALL {
            state.tab = tab;
            narrow_term.draw(|f| render_app(f, &mut state)).unwrap();
        }
        assert!((state.bar_anim - 1.0).abs() < 1e-6);
        assert_eq!(state.tab_flash, 0);
        state.tab = Tab::Overview;
        state.select_all_safe_reclaimable();
        assert_eq!(state.selected_count(), 2);
        // c previews these selections only on Overview, Envs and Temp. Neither the
        // label nor its mouse target should survive on Caches, Guard or in search.
        for (tab, searching, hint) in [
            (Tab::Envs, false, "[c]"),
            (Tab::Temp, true, "Esc"),
            (Tab::Caches, false, "Enter/c"),
            (Tab::Guard, false, "c/P"),
            (Tab::Ports, false, "/"),
            (Tab::Overview, false, "[c]"),
        ] {
            state.tab = tab;
            state.on_tab_switched();
            if searching {
                state.search_active = true;
            }
            narrow_term.draw(|f| render_app(f, &mut state)).unwrap();
            let footer: String = narrow_term.backend().buffer().content()[96 * 27..]
                .iter()
                .map(|c| c.symbol())
                .collect();
            assert!(footer.contains(hint), "{tab:?} {footer}");
            assert_eq!(footer.contains("[c]"), hint == "[c]");
            assert_eq!(
                state
                    .hits
                    .sidebar_actions
                    .iter()
                    .any(|(a, _)| *a == SidebarAction::OpenClean),
                hint == "[c]"
            );
            if tab == Tab::Caches {
                assert!(!footer.contains(" f "));
            }
            if tab == Tab::Guard {
                assert!(footer.contains("u/U"));
                assert_eq!(state.hits.guard_action_rects.len(), 4);
            }
            assert_eq!(state.selected_count(), 2);
        }
        state.expanded_tmp_groups.insert(0);
        state.env_cursor = 1;
        state.detail_scroll = 8;
        assert_eq!(state.cycle_active_disk().unwrap().name, "WorkSSD");
        assert_eq!(state.selected_count(), 0);
        assert!(state.expanded_tmp_groups.is_empty());
        assert_eq!((state.env_cursor, state.detail_scroll), (0, 0));
        assert!(state.quarantine_items.is_empty());
        let empty = state.report.as_ref().unwrap();
        assert!(empty.envs.is_empty() && empty.runtimes.is_empty() && empty.tmp_groups.is_empty());
        assert!(state.selected_cache().is_none());
        assert_eq!(
            empty.total_reclaimable_bytes() + empty.cleanable_cache_bytes(),
            0
        );
        assert_eq!(
            (empty.tmp_protected_count, empty.tmp_last_24h_bytes),
            (0, 0)
        );
        state.select_all_safe_reclaimable();
        assert_eq!(state.selected_count(), 0);
        assert!(
            state
                .build_clean_plan_from_selection(CleanMode::Quarantine, true)
                .is_none()
        );
        state.tab = Tab::Envs;
        state.env_filter = EnvFilter::Official;
        terminal.draw(|f| render_app(f, &mut state)).unwrap();
        state.tab = Tab::Overview;
        terminal.draw(|f| render_app(f, &mut state)).unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(screen.contains("WorkSSD") && !screen.contains("tick-stock-panel"));
        assert!(state.overview_cleanup_target().is_none());
        assert!(
            !state
                .hits
                .overview_targets
                .iter()
                .any(|(target, _)| { *target == devreaper::tui::state::OverviewTarget::OpenClean })
        );
        let all = state.cycle_active_disk().unwrap();
        assert!(state.all_disks_selected());
        assert_eq!(
            all.name,
            if lang == Lang::En {
                "All volumes"
            } else {
                "全部磁盘"
            }
        );
        assert!(state.overview_cleanup_target().is_some());
        assert_eq!(state.selected_cache().unwrap().id, "c1");
        assert_eq!(state.report.as_ref().unwrap().runtimes.len(), 1);
        for tab in Tab::ALL {
            state.tab = tab;
            narrow_term.draw(|f| render_app(f, &mut state)).unwrap();
            // Only the first cell of a double-width character is visible.
            let mut header = String::new();
            let mut x = 0;
            while x < 96 {
                let symbol = narrow_term
                    .backend()
                    .buffer()
                    .cell((x, 0))
                    .unwrap()
                    .symbol();
                header.push_str(symbol);
                x += unicode_width::UnicodeWidthStr::width(symbol).max(1) as u16;
            }
            assert!(header.contains(&all.name), "{tab:?} {header}");
        }
        state.tab = Tab::Overview;
        state.select_all_safe_reclaimable();
        assert_eq!(state.selected_count(), 2);
        state.cycle_active_disk();
        assert_eq!(state.active_disk_idx, 0);
        assert_eq!(state.selected_count(), 0);
        assert_eq!(state.selected_cache().unwrap().id, "c1");
        assert_eq!(state.report.as_ref().unwrap().runtimes.len(), 1);

        // 验证全部 4 个弹窗（帮助 / 清空隔离仓 / 缓存清理 / 规则编辑）在双语下无崩溃并生成点击热区
        state.modal = Some(ModalState::Help);
        narrow_term.draw(|f| render_app(f, &mut state)).unwrap();
        let help: String = screen_text(&narrow_term);
        assert!(help.contains("Enter / c / y") && help.contains("c / P"));
        assert!(help.contains("u ") && help.contains("U "));
        assert!(!help.contains("Sidebar") && !help.contains("left sidebar"));
        assert!(!state.hits.modal_buttons.is_empty());

        state.modal = None;
        state.tab = Tab::Overview;
        let report = std::sync::Arc::make_mut(state.report.as_mut().unwrap());
        report.envs.clear();
        report.tmp_groups.clear();
        assert_eq!(
            state.overview_cleanup_target(),
            Some(devreaper::tui::state::OverviewTarget::OpenCaches)
        );
        narrow_term.draw(|f| render_app(f, &mut state)).unwrap();
        let screen: String = screen_text(&narrow_term);
        assert!(screen.contains("[4]") && !screen.contains("[c]"));
        state.tab = Tab::Caches;
        let report = std::sync::Arc::make_mut(state.report.as_mut().unwrap());
        report.caches[0].category = devreaper::domain::CacheCategory::Shared;
        assert!(state.overview_cleanup_target().is_none());
        narrow_term.draw(|f| render_app(f, &mut state)).unwrap();
        let screen: String = screen_text(&narrow_term);
        assert!(!screen.contains("Enter/c") && !screen.contains("[Enter]"));

        state.modal = Some(ModalState::ConfirmPurgeAll {
            expired_only: false,
            ids: vec!["a".into(), "b".into(), "c".into()],
            total_bytes: 1024 * 1024 * 500,
        });
        terminal.draw(|f| render_app(f, &mut state)).unwrap();
        assert_eq!(state.hits.modal_buttons.len(), 2);

        state.modal = Some(ModalState::CacheClean {
            caches: vec![CacheEntry {
                category: devreaper::domain::CacheCategory::Development,
                cleanable_bytes: 2 * 1024 * 1024 * 1024,
                id: "uv1".into(),
                name: "uv cache".into(),
                path: "/tmp/uv".into(),
                dev_id: 1,
                size_bytes: 2 * 1024 * 1024 * 1024,
                file_count: 100,
                clean_hint: "uv cache prune".into(),
                clean_cmd: Some(vec!["uv".into(), "cache".into(), "prune".into()]),
            }],
            cursor: 0,
        });
        terminal.draw(|f| render_app(f, &mut state)).unwrap();
        assert_eq!(state.hits.modal_buttons.len(), 2);

        state.modal = Some(ModalState::EditRules {
            cursor: 0,
            draft: Box::new(cfg.clone()),
        });
        terminal.draw(|f| render_app(f, &mut state)).unwrap();
        assert_eq!(state.hits.modal_buttons.len(), 2);

        state.modal = Some(ModalState::ConfirmPurgeOne {
            id: "1234_demo".into(),
            name: "demo-run".into(),
            original_path: "/tmp/demo-run".into(),
            size_bytes: 2_500_000,
        });
        terminal.draw(|f| render_app(f, &mut state)).unwrap();
        assert_eq!(state.hits.modal_buttons.len(), 2);

        state.modal = Some(ModalState::ConfirmRestoreAll {
            ids: vec!["q1".into(), "q2".into(), "q3".into()],
            total_bytes: 5_000_000,
        });
        terminal.draw(|f| render_app(f, &mut state)).unwrap();
        assert_eq!(state.hits.modal_buttons.len(), 2);
    }
}

#[test]
fn cache_clean_detects_uv_lock_immediately_and_enforces_timeout() {
    let sandbox = TempDir::new().unwrap();

    #[cfg(unix)]
    {
        let lock_path = sandbox.path().join(".lock");
        let lock_file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_path)
            .unwrap();

        // 1. 模拟 `uv run` 持有共享锁：预检应毫秒级报错而不阻塞
        let rc = unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) };
        assert_eq!(rc, 0);

        let uv_cache = CacheEntry {
            category: devreaper::domain::CacheCategory::Development,
            cleanable_bytes: 100_000_000,
            id: "uv_test".into(),
            name: "uv cache".into(),
            dev_id: 0,
            path: sandbox.path().to_path_buf(),
            size_bytes: 100_000_000,
            file_count: 10,
            clean_hint: "uv cache prune".into(),
            clean_cmd: Some(vec!["uv".into(), "cache".into(), "prune".into()]),
        };
        let t0 = Instant::now();
        let res = run_cache_clean_cmd_with_timeout(&uv_cache, StdDuration::from_secs(5), None);
        assert!(res.is_err());
        assert!(
            t0.elapsed() < StdDuration::from_secs(1),
            "should fail immediately on held .lock without blocking"
        );
        drop(lock_file);
    }

    // 2. 模拟子命令挂起：超时后应自动 kill 并快速返回错误
    let slow_cmd = if cfg!(windows) {
        vec![
            "cmd".into(),
            "/C".into(),
            "ping".into(),
            "-n".into(),
            "10".into(),
            "127.0.0.1".into(),
        ]
    } else {
        vec!["sleep".into(), "10".into()]
    };
    let slow_cache = CacheEntry {
        category: devreaper::domain::CacheCategory::Development,
        cleanable_bytes: 100_000_000,
        id: "slow_test".into(),
        name: "slow cache".into(),
        dev_id: 0,
        path: sandbox.path().to_path_buf(),
        size_bytes: 100_000_000,
        file_count: 1,
        clean_hint: "sleep 10".into(),
        clean_cmd: Some(slow_cmd),
    };
    let t1 = Instant::now();
    let res = run_cache_clean_cmd_with_timeout(&slow_cache, StdDuration::from_millis(250), None);
    assert!(res.is_err());
    assert!(
        t1.elapsed() < StdDuration::from_secs(2),
        "slow child command should be terminated promptly on timeout"
    );
}

#[test]
fn signal_process_refuses_core_and_self_pids() {
    assert!(signal_process(0, true).is_err());
    assert!(signal_process(1, true).is_err());
    assert!(signal_process(std::process::id(), true).is_err());
}

#[test]
fn size_cache_parallel_batch_hits_on_unchanged_dirs() {
    let tmp = TempDir::new().unwrap();
    let d1 = tmp.path().join("a");
    let d2 = tmp.path().join("b");
    fs::create_dir(&d1).unwrap();
    fs::create_dir(&d2).unwrap();
    fs::write(d1.join("f.bin"), vec![1u8; 8192]).unwrap();
    fs::write(d2.join("f.bin"), vec![2u8; 4096]).unwrap();

    let mut cache = SizeCache::default();
    let paths = vec![d1.clone(), d2.clone()];
    let r1 = cache.measure_batch_parallel(&paths);
    let r2 = cache.measure_batch_parallel(&paths);
    assert_eq!(r1[&d1].bytes, r2[&d1].bytes);
    assert_eq!(r1[&d2].file_count, 1);
}

#[test]
fn detects_host_official_runtimes() {
    let runtimes = scan_system_runtimes(&[], None);
    assert!(!runtimes.is_empty());
    // 若已检出 rustup 工具链，则不应再重复列出 ~/.cargo/bin/rustc 代理 shim
    let has_rustup = runtimes.iter().any(|r| r.manager == "rustup");
    if has_rustup {
        assert!(
            !runtimes
                .iter()
                .any(|r| r.path.to_string_lossy().ends_with("/.cargo/bin/rustc"))
        );
    }
}

#[test]
fn quarantine_restore_expiry_and_emergency_purge_work() {
    let sandbox = TempDir::new().unwrap();
    let store = QuarantineStore::new(sandbox.path().join("vault"));
    let now = Utc::now();

    // 1. 移入延迟隔离仓后原路径消失，但可一键原路还原
    let orig = sandbox.path().join("important-run");
    fs::create_dir(&orig).unwrap();
    fs::write(orig.join("result.json"), "{\"ok\":true}").unwrap();

    let item = CleanItem {
        id: "aabbccdd1122".into(),
        kind: CleanTargetKind::Tmp,
        name: "important-run".into(),
        path: orig.clone(),
        size_bytes: 1024,
        reason: "test".into(),
        needs_dep_backup: false,
    };

    let q1 = store.quarantine_item(&item, 24, now).unwrap();
    assert!(!orig.exists());
    assert_eq!(store.list_items().len(), 1);

    // 模拟原路径已有新目录时，拒绝覆盖
    fs::create_dir(&orig).unwrap();
    assert!(store.restore_item(&q1.id, false).is_err());
    fs::remove_dir(&orig).unwrap();

    // 正常一键原路还原，文件内容完好无损
    store.restore_item(&q1.id, false).unwrap();
    assert!(orig.exists());
    assert_eq!(
        fs::read_to_string(orig.join("result.json")).unwrap(),
        "{\"ok\":true}"
    );
    assert!(store.list_items().is_empty());

    // 2. 验证到期自动释放（过期项清掉，未到期项保留）
    let old_dir = sandbox.path().join("old-batch");
    let fresh_dir = sandbox.path().join("fresh-batch");
    fs::create_dir(&old_dir).unwrap();
    fs::create_dir(&fresh_dir).unwrap();

    let old_item = CleanItem {
        id: "old111112222".into(),
        kind: CleanTargetKind::Tmp,
        name: "old-batch".into(),
        path: old_dir,
        size_bytes: 5_000_000,
        reason: "old".into(),
        needs_dep_backup: false,
    };
    let fresh_item = CleanItem {
        id: "new333334444".into(),
        kind: CleanTargetKind::Tmp,
        name: "fresh-batch".into(),
        path: fresh_dir,
        size_bytes: 8_000_000,
        reason: "fresh".into(),
        needs_dep_backup: false,
    };

    store
        .quarantine_item(&old_item, 1, now - Duration::hours(5))
        .unwrap();
    store.quarantine_item(&fresh_item, 24, now).unwrap();

    let exp = store.purge_expired(now, false);
    assert_eq!(exp.purged_count, 1);
    assert_eq!(exp.freed_bytes, 5_000_000);
    assert_eq!(store.list_items().len(), 1);
    assert_eq!(store.list_items()[0].name, "fresh-batch");

    // 3. 验证低盘急救穿透释放（连未到期的旧批次也能按需释放保底不爆盘）
    let emg = store.purge_emergency(None, 1_000_000, false);
    assert_eq!(emg.purged_count, 1);
    assert_eq!(emg.freed_bytes, 8_000_000);
    assert!(store.list_items().is_empty());

    // 4. 验证全部还原（含冲突路径自动跳过、其余全部原路还原）
    let d_ok = sandbox.path().join("restore-ok");
    let d_conflict = sandbox.path().join("restore-conflict");
    fs::create_dir(&d_ok).unwrap();
    fs::create_dir(&d_conflict).unwrap();
    fs::write(d_ok.join("a.txt"), "ok").unwrap();
    fs::write(d_conflict.join("b.txt"), "old").unwrap();

    store
        .quarantine_item(
            &CleanItem {
                id: "rest11112222".into(),
                kind: CleanTargetKind::Tmp,
                name: "restore-ok".into(),
                path: d_ok.clone(),
                size_bytes: 2048,
                reason: "test".into(),
                needs_dep_backup: false,
            },
            24,
            now,
        )
        .unwrap();
    store
        .quarantine_item(
            &CleanItem {
                id: "rest33334444".into(),
                kind: CleanTargetKind::Tmp,
                name: "restore-conflict".into(),
                path: d_conflict.clone(),
                size_bytes: 4096,
                reason: "test".into(),
                needs_dep_backup: false,
            },
            24,
            now,
        )
        .unwrap();

    // 在 d_conflict 原路径新建占位目录，确认不会覆盖它
    fs::create_dir(&d_conflict).unwrap();
    let rsum = store.restore_all(false);
    assert_eq!(rsum.restored_count, 1);
    assert_eq!(rsum.restored_bytes, 2048);
    assert_eq!(rsum.errors.len(), 1);
    assert_eq!(fs::read_to_string(d_ok.join("a.txt")).unwrap(), "ok");
    assert_eq!(store.list_items().len(), 1);
}

#[test]
fn remove_permanent_handles_readonly_files_and_logs_rotate_cleanly() {
    let sandbox = TempDir::new().unwrap();

    // 1. 模拟 Go mod cache / Windows 只读属性文件目录
    let ro_dir = sandbox.path().join("readonly-mod");
    let nested = ro_dir.join("pkg");
    fs::create_dir_all(&nested).unwrap();
    let ro_file = nested.join("mod.go");
    fs::write(&ro_file, "package mod").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&ro_file, fs::Permissions::from_mode(0o444)).unwrap();
        fs::set_permissions(&nested, fs::Permissions::from_mode(0o555)).unwrap();
    }
    #[cfg(not(unix))]
    {
        let mut perms = fs::metadata(&ro_file).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&ro_file, perms).unwrap();
    }

    devreaper::platform::trash::remove_permanent(&ro_dir).unwrap();
    assert!(!ro_dir.exists());

    // 2. 验证 JSONL 审计日志轮转封顶与纯文本 guard.log 截断
    let audit_file = sandbox.path().join("audit.jsonl");
    let big_body = (0..100)
        .map(|i| format!("{{\"idx\":{i},\"pad\":\"{}\"}}", "x".repeat(60)))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    fs::write(&audit_file, &big_body).unwrap();
    let rotated = devreaper::cleaner::audit::rotate_jsonl_if_needed(&audit_file, 1024, 20).unwrap();
    assert!(rotated);
    let kept: Vec<_> = fs::read_to_string(&audit_file)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(kept.len(), 20);
    assert!(kept.last().unwrap().contains("\"idx\":99"));

    let text_log = sandbox.path().join("guard.log");
    let lines = (0..200)
        .map(|i| format!("[2026-12-15] tick line #{i:03} padding-data"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    fs::write(&text_log, &lines).unwrap();
    devreaper::cleaner::audit::truncate_text_log_if_large(&text_log, 1024, 512);
    let after = fs::read_to_string(&text_log).unwrap();
    assert!(after.len() <= 512);
    assert!(after.contains("tick line #199"));
}

#[test]
fn env_whitelist_protects_from_cleanup_and_marks_active() {
    let sandbox = TempDir::new().unwrap();
    let venv = sandbox.path().join("demo/.venv");
    fs::create_dir_all(venv.join("bin")).unwrap();
    fs::write(
        venv.join("pyvenv.cfg"),
        "home = /opt/missing-python-3.9/bin\nversion = 3.9.0\n",
    )
    .unwrap();

    let mut cfg = Config::default();
    cfg.scan.project_roots = vec![sandbox.path().display().to_string()];
    cfg.scan.scan_home_wide = false;

    // 加白名单前：允许清理且会被判为孤儿/损坏
    assert!(validate_safe_target(&venv, &cfg).is_ok());
    assert!(cfg.toggle_protected_env(&venv));
    assert!(cfg.is_protected_env(&venv));

    // 加白名单后：安全锁拒绝删除，且分析器强制归类为活跃保护态
    assert!(validate_safe_target(&venv, &cfg).is_err());
    let raw = discover_all_envs(&cfg);
    let analyzed = analyze_envs(
        raw,
        &cfg,
        &ProcessSnapshot::default(),
        &OpenFileSnapshot::default(),
        &ScheduledTaskIndex::default(),
        &ActivityLedger::default(),
        Utc::now(),
    );
    assert_eq!(analyzed.len(), 1);
    assert_eq!(analyzed[0].status, EnvStatus::Active);

    // 再按一次移出白名单
    assert!(!cfg.toggle_protected_env(&venv));
    assert!(!cfg.is_protected_env(&venv));
}

#[test]
fn config_set_field_validates_bounds_and_embedded_skill_is_valid() {
    let mut cfg = Config::default();
    assert!(cfg.set_field("guard.tmp_max_gb", "35").is_ok());
    assert_eq!(cfg.guard.tmp_max_gb, 35.0);
    assert!(cfg.set_field("guard.tmp_max_gb", "1").is_err());
    assert!(cfg.set_field("guard.auto_reap_mode", "quarantine").is_ok());
    assert!(cfg.set_field("guard.auto_reap_mode", "invalid").is_err());
    assert!(cfg.set_field("unknown.key", "1").is_err());

    let skill = devreaper::cli::EMBEDDED_SKILL_MD.replace("\r\n", "\n");
    assert!(skill.starts_with("---\nname: devreaper\n"));
    assert!(skill.contains("NEVER run bare `devreaper`"));
    assert!(skill.contains("devreaper check"));
    assert!(skill.contains("devreaper cache clean"));
    assert!(skill.contains("devreaper archive create"));
    assert!(skill.contains("Archive-Before-Reap"));
}

#[test]
fn archive_create_preserves_small_artifacts_skips_large_and_indexes_custom_out() {
    use devreaper::cleaner::{ArchiveCreateOptions, ArchiveStore};

    let sandbox = TempDir::new().unwrap();
    let store = ArchiveStore::new(sandbox.path().join("archives"));
    let exp_dir = sandbox.path().join("tmp-backtest-01");
    fs::create_dir_all(exp_dir.join("charts")).unwrap();

    // 写入高价值小成果 + 超大中间数据文件
    fs::write(exp_dir.join("metrics.csv"), "run,sharpe\nv1,2.15\n").unwrap();
    fs::write(exp_dir.join("params.json"), "{\"window\":20}").unwrap();
    fs::write(exp_dir.join("charts/equity.png"), vec![0x89u8; 4096]).unwrap();
    fs::write(exp_dir.join("raw_bars.parquet"), vec![7u8; 3 * 1024 * 1024]).unwrap();

    // 1. 默认归档：max_copy = 1 MiB -> 小文件全保全，3 MiB parquet 自动跳过但记入大文件清册
    let m1 = store
        .create_archive(
            ArchiveCreateOptions {
                name: "a-share-momentum".into(),
                sources: vec![exp_dir.clone()],
                out_dir: None,
                summary_markdown: Some("## 1. Conclusion\n- Sharpe 2.15 on v1".into()),
                note: "stage 1 done".into(),
                max_copy_bytes: 1024 * 1024,
                max_total_copy_bytes: 10 * 1024 * 1024,
                extra_extensions: Vec::new(),
            },
            Utc::now(),
        )
        .unwrap();

    assert_eq!(m1.preserved_files.len(), 3);
    assert_eq!(m1.skipped_large_count, 1);
    assert!(m1.skipped_large_bytes >= 3 * 1024 * 1024);
    assert!(
        m1.sources[0]
            .largest_files
            .iter()
            .any(|f| f.rel_path == "raw_bars.parquet")
    );
    let md_path = m1.archive_dir.join("ARCHIVE.md");
    let md_content = fs::read_to_string(&md_path).unwrap();
    assert!(md_content.contains("Sharpe 2.15 on v1"));
    assert!(md_content.contains("metrics.csv"));
    assert!(md_content.contains("raw_bars.parquet"));

    // 2. 自定义 `--out` 项目内归档：仍能通过全局索引被 `list_archives` 和 `load_archive` 查到
    let custom_out = sandbox.path().join("project-archives/run-2");
    let m2 = store
        .create_archive(
            ArchiveCreateOptions {
                name: "custom-project-run".into(),
                sources: vec![exp_dir],
                out_dir: Some(custom_out.clone()),
                summary_markdown: None,
                note: String::new(),
                max_copy_bytes: 1024 * 1024,
                max_total_copy_bytes: 10 * 1024 * 1024,
                extra_extensions: Vec::new(),
            },
            Utc::now() + Duration::seconds(2),
        )
        .unwrap();

    assert_eq!(m2.archive_dir, custom_out);
    let listed = store.list_archives();
    assert_eq!(listed.len(), 2);
    let (loaded, loaded_md) = store.load_archive(&m1.id[..18]).unwrap();
    assert_eq!(loaded.id, m1.id);
    assert!(loaded_md.contains("Sharpe 2.15 on v1"));
}

#[test]
fn detects_manifest_verified_build_artifacts_without_false_positives_and_parses_docker_sizes() {
    use devreaper::domain::EnvKind;
    use devreaper::scanner::env_detector::parse_docker_size;

    let sandbox = TempDir::new().unwrap();

    // 1. 合法 Rust target（同级有 Cargo.toml，且 > 1 MiB）-> 应检出
    let rust_proj = sandbox.path().join("rust-app");
    fs::create_dir_all(rust_proj.join("target/debug")).unwrap();
    fs::write(rust_proj.join("Cargo.toml"), "[package]\nname = \"a\"\n").unwrap();
    fs::write(rust_proj.join("target/debug/app"), vec![1u8; 2 * 1024 * 1024]).unwrap();

    // 2. 普通 Go 源码目录 `go-app/internal/build`（无 build.gradle）-> 绝不能误检
    let go_src_build = sandbox.path().join("go-app/internal/build");
    fs::create_dir_all(&go_src_build).unwrap();
    fs::write(sandbox.path().join("go-app/go.mod"), "module demo\n").unwrap();
    fs::write(go_src_build.join("build.go"), vec![2u8; 2 * 1024 * 1024]).unwrap();

    // 3. 合法 PHP vendor（同级有 composer.json）-> 应检出
    let php_proj = sandbox.path().join("php-app");
    fs::create_dir_all(php_proj.join("vendor/pkg")).unwrap();
    fs::write(php_proj.join("composer.json"), "{}").unwrap();
    fs::write(php_proj.join("vendor/pkg/index.php"), "<?php").unwrap();

    let mut cfg = Config::default();
    cfg.scan.project_roots = vec![sandbox.path().display().to_string()];
    cfg.scan.scan_home_wide = false;
    cfg.scan.include_build_artifacts = true;

    let found = discover_all_envs(&cfg);
    assert!(found.iter().any(|e| e.kind == EnvKind::RustTarget));
    assert!(found.iter().any(|e| e.kind == EnvKind::PhpVendor));
    assert!(
        !found.iter().any(|e| e.path == go_src_build),
        "Go source dir named `build` must never be mistaken for a build artifact"
    );

    // 4. 验证 Docker `system df` 体积字符串解析
    assert!(parse_docker_size("10.47GB") > 10 * 1024 * 1024 * 1024);
    assert!(parse_docker_size("3.285GB (11%)") > 3 * 1024 * 1024 * 1024);
    assert!(parse_docker_size("561.9MB (27%)") > 560 * 1024 * 1024);
    assert_eq!(parse_docker_size("0B"), 0);
}
