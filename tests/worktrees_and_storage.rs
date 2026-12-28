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
