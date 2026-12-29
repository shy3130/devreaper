use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use tempfile::TempDir;

const MIB: usize = 1024 * 1024;

fn run_git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "DevReaper Test")
        .env("GIT_AUTHOR_EMAIL", "test@devreaper.local")
        .env("GIT_COMMITTER_NAME", "DevReaper Test")
        .env("GIT_COMMITTER_EMAIL", "test@devreaper.local")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("git must be installed to run worktree tests");
    assert!(
        out.status.success(),
        "git {:?} failed:\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn bin_with_home(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_devreaper"));
    for key in [
        "HF_HOME",
        "HF_HUB_CACHE",
        "HUGGINGFACE_HUB_CACHE",
        "OLLAMA_MODELS",
        "MODELSCOPE_CACHE",
        "TORCH_HOME",
        "COLIMA_HOME",
        "PLAYWRIGHT_BROWSERS_PATH",
    ] {
        cmd.env_remove(key);
    }
    cmd.env("HOME", home)
        .env("USERPROFILE", home)
        .env("LOCALAPPDATA", home.join("local"))
        .env("APPDATA", home.join("roaming"))
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .args(["--lang", "en"]);
    cmd
}

#[test]
fn worktree_audit_and_safe_clean_protects_dirty_locked_env_and_unmerged() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();

    let main_repo = tmp.path().join("demo-repo");
    fs::create_dir_all(&main_repo).unwrap();
    run_git(&main_repo, &["init", "-b", "main"]);
    fs::write(main_repo.join("README.md"), "# demo\n").unwrap();
    fs::write(main_repo.join(".gitignore"), ".venv/\n.env\n").unwrap();
    run_git(&main_repo, &["add", "."]);
    run_git(&main_repo, &["commit", "-m", "initial"]);

    // 1. Clean merged worktree with an embedded .venv (should be cleanable)
    let wt_merged = tmp.path().join("wt-merged");
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "feat/merged",
            wt_merged.to_str().unwrap(),
        ],
    );
    fs::create_dir_all(wt_merged.join(".venv/bin")).unwrap();
    fs::write(wt_merged.join(".venv/pyvenv.cfg"), "version = 3.12.1\n").unwrap();
    fs::write(wt_merged.join(".venv/bin/payload.bin"), vec![7u8; 2 * MIB]).unwrap();

    // 2. Clean worktree with an unmerged commit ahead of main (MUST NOT be cleanable)
    let wt_unmerged = tmp.path().join("wt-unmerged");
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "feat/unmerged",
            wt_unmerged.to_str().unwrap(),
        ],
    );
    fs::write(wt_unmerged.join("wip.txt"), "important commit\n").unwrap();
    run_git(&wt_unmerged, &["add", "wip.txt"]);
    run_git(&wt_unmerged, &["commit", "-m", "unmerged work"]);

    // 3. Dirty worktree at merged HEAD (MUST be protected)
    let wt_dirty = tmp.path().join("wt-dirty");
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "feat/dirty",
            wt_dirty.to_str().unwrap(),
        ],
    );
    fs::write(wt_dirty.join("untracked.txt"), "do not delete\n").unwrap();

    // 4. Locked clean merged worktree (MUST be protected)
    let wt_locked = tmp.path().join("wt-locked");
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "feat/locked",
            wt_locked.to_str().unwrap(),
        ],
    );
    run_git(
        &main_repo,
        &[
            "worktree",
            "lock",
            "--reason",
            "pinned",
            wt_locked.to_str().unwrap(),
        ],
    );

    // 5. Clean merged worktree containing a local .env file (MUST be protected)
    let wt_env = tmp.path().join("wt-env");
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "feat/local-env",
            wt_env.to_str().unwrap(),
        ],
    );
    fs::write(wt_env.join(".env"), "API_KEY=secret\n").unwrap();

    // 6. Missing worktree directory (prunable metadata -> cleanable)
    let wt_missing = tmp.path().join("wt-missing");
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "feat/missing",
            wt_missing.to_str().unwrap(),
        ],
    );
    fs::remove_dir_all(&wt_missing).unwrap();

    // Audit via CLI JSON
    let list_out = bin_with_home(&home)
        .args(["worktree", "list", "--workspace"])
        .arg(&main_repo)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        list_out.status.success(),
        "{}",
        String::from_utf8_lossy(&list_out.stderr)
    );
    let report: Value = serde_json::from_slice(&list_out.stdout).unwrap();
    assert_eq!(report["repo_count"], 1);
    assert_eq!(report["worktree_count"], 6);
    assert_eq!(report["cleanable_count"], 2);
    assert_eq!(report["merged_count"], 1);
    assert_eq!(report["prunable_count"], 1);
    let entries = report["worktrees"].as_array().unwrap();
    let find = |name: &str| entries.iter().find(|w| w["name"] == name).unwrap();

    let merged = find("wt-merged");
    assert_eq!(merged["status"], "merged");
    assert_eq!(merged["cleanable"], true);
    assert!(merged["env_bytes"].as_u64().unwrap() >= 2 * MIB as u64);

    let unmerged = find("wt-unmerged");
    assert_eq!(unmerged["status"], "active");
    assert_eq!(unmerged["cleanable"], false);
    assert_eq!(unmerged["ahead_count"], 1);

    let dirty = find("wt-dirty");
    assert_eq!(dirty["status"], "protected");
    assert_eq!(dirty["dirty"], true);
    assert_eq!(dirty["cleanable"], false);

    let locked = find("wt-locked");
    assert_eq!(locked["status"], "protected");
    assert_eq!(locked["locked"], true);
    assert_eq!(locked["cleanable"], false);

    let local_env = find("wt-env");
    assert_eq!(local_env["status"], "protected");
    assert_eq!(local_env["local_env_files"], json!([".env"]));
    assert_eq!(local_env["cleanable"], false);

    let missing = find("wt-missing");
    assert_eq!(missing["status"], "prunable");
    assert_eq!(missing["prunable"], true);
    assert_eq!(missing["cleanable"], true);

    // Dry-run preview must NOT remove anything
    let preview_out = bin_with_home(&home)
        .args(["worktree", "clean", "--workspace"])
        .arg(&main_repo)
        .arg("--json")
        .output()
        .unwrap();
    assert!(preview_out.status.success());
    let plan: Value = serde_json::from_slice(&preview_out.stdout).unwrap();
    assert_eq!(plan["dry_run"], true);
    assert_eq!(plan["item_count"], 2);
    assert!(wt_merged.is_dir());

    // Apply cleanup: removes only wt-merged and prunes wt-missing
    let apply_out = bin_with_home(&home)
        .args(["worktree", "clean", "--workspace"])
        .arg(&main_repo)
        .args(["--apply", "--json"])
        .output()
        .unwrap();
    assert!(
        apply_out.status.success(),
        "{}",
        String::from_utf8_lossy(&apply_out.stderr)
    );
    let outcome: Value = serde_json::from_slice(&apply_out.stdout).unwrap();
    assert_eq!(outcome["ok"], true);
    assert_eq!(outcome["removed_count"], 1);
    assert_eq!(outcome["pruned_count"], 1);
    assert_eq!(outcome["failed"], 0);
    assert!(outcome["reclaimed_bytes"].as_u64().unwrap() >= 2 * MIB as u64);

    assert!(!wt_merged.exists());
    assert!(!main_repo.join(".git/worktrees/wt-missing").exists());
    assert!(wt_unmerged.join("wip.txt").is_file());
    assert!(wt_dirty.join("untracked.txt").is_file());
    assert!(wt_locked.is_dir());
    assert!(wt_env.join(".env").is_file());
    assert!(main_repo.join("README.md").is_file());

    // Verify MCP list_worktrees sees the 4 remaining protected/unmerged worktrees
    let mut mcp = bin_with_home(&home)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = mcp.stdin.as_mut().unwrap();
        writeln!(
            stdin,
            "{}",
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "list_worktrees",
                    "arguments": { "workspace": main_repo }
                }
            })
        )
        .unwrap();
    }
    let mcp_out = mcp.wait_with_output().unwrap();
    assert!(mcp_out.status.success());
    let resp: Value = serde_json::from_slice(&mcp_out.stdout).unwrap();
    let sc = &resp["result"]["structuredContent"];
    assert_eq!(sc["worktree_count"], 4);
    assert_eq!(sc["cleanable_count"], 0);
}

fn ignored_fixture(home: &Path, names: &[&str]) -> std::path::PathBuf {
    let repo = home.join("project");
    fs::create_dir_all(repo.join("frontend")).unwrap();
    fs::create_dir_all(repo.join("backend")).unwrap();
    run_git(&repo, &["init", "-b", "main"]);
    fs::write(
        repo.join(".gitignore"),
        "backend/.env*\nbackend/data/\ntarget/\nnode_modules/\n.venv/\nbuild/\n__pycache__/\n.mypy_cache/\n",
    )
    .unwrap();
    fs::write(repo.join("Cargo.toml"), "[package]\nname = 'sample'\n").unwrap();
    fs::write(repo.join("frontend/package.json"), "{}").unwrap();
    fs::write(
        repo.join("backend/module.py"),
        "# source for the bytecode cache",
    )
    .unwrap();
    fs::write(repo.join(".git/info/exclude"), "private notes/\n").unwrap();
    let excludes = home.join("user-ignore");
    fs::write(&excludes, "/user-only.bin\n").unwrap();
    run_git(
        &repo,
        &["config", "core.excludesFile", excludes.to_str().unwrap()],
    );
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-m", "project manifests"]);
    for name in names {
        let wt = home.join(name);
        run_git(
            &repo,
            &["worktree", "add", "-b", name, wt.to_str().unwrap()],
        );
    }
    repo
}

fn put_local(root: &Path, relative: &str) {
    let file = root.join(relative);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, "local-only payload").unwrap();
}

#[test]
fn worktree_clean_keeps_ignored_local_data_and_removes_rebuildable_outputs() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    let keep = [
        ("with-env", "backend/.env"),
        ("with-data", "backend/data/demo.db"),
        ("mixed", "backend/data/unrecognized"),
        ("excluded", "private notes/本地记录.txt"),
        ("user-rule", "user-only.bin"),
        ("ambiguous", "backend/build/notes.txt"),
        ("unrecognized", "target/notes.txt"),
        ("user-file", "target/debug/data/notes.txt"),
        ("orphan", "backend/__pycache__/lost.pyc"),
        ("in-output", "target/debug/.env.local"),
        ("database", "target/debug/local.sqlite"),
        ("local-in-deps", "frontend/node_modules/pkg/.env.production"),
        ("credential", "frontend/node_modules/pkg/private.pem"),
    ];
    let mut names: Vec<_> = keep.iter().map(|(name, _)| *name).collect();
    names.push("outputs");
    let repo = ignored_fixture(home, &names);
    for (name, path) in keep {
        put_local(&home.join(name), path);
    }
    for name in ["outputs", "mixed"] {
        for path in [
            "target/debug/deps/libsample.rlib",
            "target/debug/sample",
            "target/debug/build/example/out/generated.rs",
            "target/release/sample.exe",
            "target/aarch64-apple-darwin/release/deps/libsample.rlib",
            "target/.rustc_info.json",
            "frontend/node_modules/pkg/index.js",
            "backend/.venv/pyvenv.cfg",
            "backend/.venv/bin/python",
            "backend/.venv/lib/python3.12/site-packages/certifi/cacert.pem",
            "backend/__pycache__/module.cpython-312.pyc",
            "backend/.mypy_cache/3.12/cache.db",
        ] {
            put_local(&home.join(name), path);
        }
        fs::write(
            home.join(name).join("backend/.mypy_cache/CACHEDIR.TAG"),
            "Signature: 8a477f597d28d172789f06886806bc55\n",
        )
        .unwrap();
    }
    let invoke = |action: &str, extra: &[&str]| {
        let out = bin_with_home(home)
            .args(["worktree", action, "--json", "--workspace"])
            .arg(&repo)
            .args(extra)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let audit = invoke("list", &[]);
    assert!(!audit.to_string().contains("local-only payload"));
    let row = |name: &str| {
        audit["worktrees"]
            .as_array()
            .unwrap()
            .iter()
            .find(|wt| wt["name"] == name)
            .unwrap()
    };
    for (name, path) in keep {
        let entry = row(name);
        assert_eq!(entry["dirty"], false);
        assert_eq!(entry["merged"], true);
        assert_eq!(entry["ignored_local_count"], 1, "{entry}");
        assert_eq!(entry["cleanable"], false, "{entry}");
        assert_eq!(entry["status"], "protected");
        assert!(entry["reason"].as_str().unwrap().contains(path), "{entry}");
    }
    assert_eq!(row("with-env")["local_env_files"], json!(["backend/.env"]));
    assert_eq!(row("outputs")["cleanable"], true, "{}", row("outputs"));
    assert_eq!(row("outputs")["ignored_local_count"], 0);
    let plan = invoke("clean", &[]);
    assert_eq!(plan["item_count"], 1);
    assert_eq!(plan["items"][0]["name"], "outputs");
    assert!(home.join("outputs").is_dir());
    // Exported Git variables take precedence over -C unless explicitly cleared.
    let hook = bin_with_home(home)
        .env("GIT_DIR", repo.join(".git"))
        .env("GIT_WORK_TREE", &repo)
        .env("GIT_INDEX_FILE", repo.join(".git/index"))
        .args(["worktree", "clean", "--json", "--workspace"])
        .arg(&repo)
        .output()
        .unwrap();
    assert!(
        hook.status.success(),
        "{}",
        String::from_utf8_lossy(&hook.stderr)
    );
    let hook_plan: Value = serde_json::from_slice(&hook.stdout).unwrap();
    assert_eq!(hook_plan["item_count"], 1);
    assert_eq!(hook_plan["items"][0]["name"], "outputs");
    let outcome = invoke("clean", &["--apply"]);
    assert_eq!(outcome["removed_count"], 1, "{outcome}");
    assert!(!home.join("outputs").exists());
    for (name, path) in keep {
        assert_eq!(
            fs::read_to_string(home.join(name).join(path)).unwrap(),
            "local-only payload"
        );
    }
    assert!(
        home.join("mixed/target/debug/deps/libsample.rlib")
            .is_file()
    );
}

#[cfg(unix)]
#[test]
fn worktree_incomplete_ignored_inventory_cannot_authorize_removal() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    let repo = ignored_fixture(home, &["unreadable"]);
    let local = home.join("unreadable/backend/data/keep");
    put_local(&home.join("unreadable"), "backend/data/keep");
    // Git can report an unreadable directory on stderr and still exit 0.
    // Simulate that without relying on the test runner's file permissions.
    let wrapper = home.join("git");
    fs::write(
        &wrapper,
        r#"#!/bin/sh
case " $* " in
    *" ls-files "*) echo "warning: cannot open directory" >&2; exit 0 ;;
esac
PATH="$ORIGINAL_PATH" exec git "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    let original_path = std::env::var_os("PATH").unwrap();
    let path = std::env::join_paths(
        std::iter::once(home.to_owned()).chain(std::env::split_paths(&original_path)),
    )
    .unwrap();
    let invoke = |args: &[&str]| {
        let out = bin_with_home(home)
            .env("ORIGINAL_PATH", &original_path)
            .env("PATH", &path)
            .arg("worktree")
            .args(args)
            .args(["--json", "--workspace"])
            .arg(&repo)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let audit = invoke(&["list"]);
    let entry = &audit["worktrees"][0];
    assert_eq!(entry["dirty"], false, "{entry}");
    assert_eq!(entry["cleanable"], false, "{entry}");
    assert!(entry["ignored_local_count"].is_null());
    assert!(
        entry["reason"]
            .as_str()
            .unwrap()
            .contains("Could not verify all Git-ignored files")
    );
    assert_eq!(invoke(&["clean", "--apply"])["removed_count"], 0);
    assert_eq!(fs::read_to_string(local).unwrap(), "local-only payload");
}

#[test]
fn worktree_confirm_rechecks_ignored_files_created_after_preview() {
    use std::io::{BufRead, BufReader};

    let tmp = TempDir::new().unwrap();
    let home = tmp.path();
    ignored_fixture(home, &["changed"]);
    let wt = home.join("changed");
    put_local(&wt, "target/debug/deps/sample.rlib");
    let mut child = bin_with_home(home)
        .args(["mcp", "--panel"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut call = |id: u32, args: Value| {
        let req = json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
            "params":{"name":"clean_worktrees","arguments":args}});
        writeln!(stdin, "{req}").unwrap();
        let reply: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        assert_ne!(reply["result"]["isError"], true, "{reply}");
        reply["result"]["structuredContent"].clone()
    };
    let preview = call(1, json!({"action":"preview", "only":["changed"]}));
    assert_eq!(preview["plan"]["item_count"], 1, "{preview}");
    put_local(&wt, "backend/data/after-preview");
    let result = call(
        2,
        json!({"action":"confirm","confirmation_id":preview["confirmation_id"]}),
    );
    drop(stdin);
    assert!(child.wait().unwrap().success());
    assert_eq!(result["removed_count"], 0, "{result}");
    assert_eq!(result["skipped_runtime"], 1, "{result}");
    assert!(
        result["skipped"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("backend/data/after-preview")
    );
    assert!(wt.join("backend/data/after-preview").is_file());
    assert!(wt.join("target/debug/deps/sample.rlib").is_file());
}

#[test]
fn storage_inspects_models_and_vms_read_only_without_polluting_cache_list() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path();

    let hf_model = home.join(".cache/huggingface/hub/models--Qwen--Qwen2.5-7B/model.safetensors");
    fs::create_dir_all(hf_model.parent().unwrap()).unwrap();
    fs::write(&hf_model, vec![1u8; 3 * MIB]).unwrap();

    let ollama_blob = home.join(".ollama/models/blobs/sha256-demo");
    fs::create_dir_all(ollama_blob.parent().unwrap()).unwrap();
    fs::write(&ollama_blob, vec![2u8; 2 * MIB]).unwrap();

    let colima_disk = home.join(".colima/default/disk.img");
    fs::create_dir_all(colima_disk.parent().unwrap()).unwrap();
    fs::write(&colima_disk, vec![3u8; 2 * MIB]).unwrap();

    #[cfg(unix)]
    {
        // Sparse virtual disk image: 256 GiB logical length, 0 allocated blocks.
        fs::File::create(home.join(".colima/default/sparse.raw"))
            .unwrap()
            .set_len(1 << 38)
            .unwrap();
    }

    // 1. Default `devreaper storage --min-mb 1 --json` does NOT probe docker
    let out = bin_with_home(home)
        .args(["storage", "--min-mb", "1", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["read_only"], true);
    assert!(report.get("docker").is_none());
    let entries = report["entries"].as_array().unwrap();
    assert!(entries.len() >= 3, "{entries:?}");
    assert!(entries.iter().all(|e| e["read_only"] == true));

    let hf = entries
        .iter()
        .find(|e| e["name"].as_str().unwrap().contains("HuggingFace"))
        .unwrap();
    assert_eq!(hf["category"], "ai_models");
    let top = hf["top_items"].as_array().unwrap();
    assert_eq!(top[0]["name"], "Qwen/Qwen2.5-7B");

    #[cfg(unix)]
    {
        let colima = entries
            .iter()
            .find(|e| e["name"].as_str().unwrap().contains("Colima"))
            .unwrap();
        // Allocated bytes must stay near 2 MiB, never inflated by the 256 GiB sparse file.
        assert!(
            colima["size_bytes"].as_u64().unwrap() < 64 * MIB as u64,
            "sparse file inflated size: {colima:?}"
        );
    }

    // 2. Verify `devreaper cache list` STILL strictly excludes AI models & VMs
    let cache_out = bin_with_home(home)
        .args(["cache", "list", "--json"])
        .output()
        .unwrap();
    assert!(cache_out.status.success());
    let caches: Value = serde_json::from_slice(&cache_out.stdout).unwrap();
    assert!(
        caches
            .as_array()
            .unwrap()
            .iter()
            .all(|c| !c["path"].as_str().unwrap().starts_with(home.to_str().unwrap())),
        "cache list must continue excluding models and VMs: {caches:?}"
    );

    // 3. Explicit `--docker` probes docker system df and parses reclaimable bytes
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let fake_bin = home.join("fake-bin");
        fs::create_dir_all(&fake_bin).unwrap();
        let docker = fake_bin.join("docker");
        fs::write(
            &docker,
            r#"#!/bin/sh
echo '{"Type":"Images","TotalCount":"4","Active":"1","Size":"2.5GB","Reclaimable":"1.2GB (48%)"}'
echo '{"Type":"Build Cache","TotalCount":"12","Active":"0","Size":"600MB","Reclaimable":"600MB"}'
"#,
        )
        .unwrap();
        fs::set_permissions(&docker, fs::Permissions::from_mode(0o700)).unwrap();

        let docker_out = bin_with_home(home)
            .env("PATH", &fake_bin)
            .args(["storage", "--min-mb", "1", "--docker", "--json"])
            .output()
            .unwrap();
        assert!(docker_out.status.success());
        let rep: Value = serde_json::from_slice(&docker_out.stdout).unwrap();
        assert_eq!(rep["docker"]["available"], true);
        let items = rep["docker"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[1]["kind"], "Build Cache");
        assert!(items[1]["reclaimable_bytes"].as_u64().unwrap() > 500 * MIB as u64);
    }

    // 4. Verify MCP `inspect_storage` works cleanly
    let mut mcp = bin_with_home(home)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = mcp.stdin.as_mut().unwrap();
        writeln!(
            stdin,
            "{}",
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "inspect_storage",
                    "arguments": { "min_mb": 1, "include_docker": false }
                }
            })
        )
        .unwrap();
    }
    let mcp_out = mcp.wait_with_output().unwrap();
    assert!(mcp_out.status.success());
    let resp: Value = serde_json::from_slice(&mcp_out.stdout).unwrap();
    assert_eq!(resp["result"]["structuredContent"]["read_only"], true);
    assert!(
        resp["result"]["structuredContent"]["ai_models_bytes"]
            .as_u64()
            .unwrap()
            >= 5 * MIB as u64
    );
}
