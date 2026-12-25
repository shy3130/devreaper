#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

fn setup_fake_release() -> (TempDir, String) {
    let tmp = TempDir::new().unwrap();
    // Resolve archive target using the same platform mapping as install.sh.
    let target = match std::env::consts::OS {
        "macos" if std::env::consts::ARCH == "aarch64" => "aarch64-apple-darwin",
        "macos" => "x86_64-apple-darwin",
        "linux" if std::env::consts::ARCH == "aarch64" => "aarch64-unknown-linux-gnu",
        _ => "x86_64-unknown-linux-gnu",
    };
    let base = format!("devreaper-v0.2.0-{target}");
    let dir = tmp.path().join(&base);
    fs::create_dir_all(&dir).unwrap();

    let stub = dir.join("devreaper");
    // Stub records every invocation's args into $DEVREAPER_STUB_LOG; never touches real launchd/systemd.
    fs::write(
        &stub,
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"${DEVREAPER_STUB_LOG}\"\nif [ \"${1:-}\" = \"--version\" ]; then echo 'devreaper 0.2.0'; fi\nexit 0\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let archive = tmp.path().join(format!("{base}.tar.gz"));
    let ok = Command::new("tar")
        .current_dir(tmp.path())
        .args(["-czf", archive.to_str().unwrap(), &base])
        .status()
        .unwrap();
    assert!(ok.success());
    let sha = Command::new("sh")
        .arg("-c")
        .arg(format!(
            "shasum -a 256 '{}' 2>/dev/null || sha256sum '{}'",
            archive.display(),
            archive.display()
        ))
        .output()
        .unwrap();
    assert!(sha.status.success());
    let sum = String::from_utf8_lossy(&sha.stdout)
        .split_whitespace()
        .next()
        .unwrap()
        .to_string();
    fs::write(tmp.path().join(format!("{base}.tar.gz.sha256")), format!("{sum}  {base}.tar.gz\n"))
        .unwrap();

    let url = format!("file://{}", tmp.path().display());
    (tmp, url)
}

#[test]
fn install_refreshes_guard_only_when_service_unit_or_plist_exists() {
    // Case 1: only ~/.config/devreaper/config.toml exists -> MUST NOT call guard install.
    let (rel_tmp, base_url) = setup_fake_release();
    let sb1 = TempDir::new().unwrap();
    let home1 = sb1.path().join("home");
    let install_dir1 = sb1.path().join("bin");
    fs::create_dir_all(home1.join(".config/devreaper")).unwrap();
    let cfg_path = home1.join(".config/devreaper/config.toml");
    fs::write(&cfg_path, "language = \"zh\"\n").unwrap();
    let log1 = sb1.path().join("stub.log");

    let out1 = Command::new("sh")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/install.sh"))
        .arg("--version")
        .arg("v0.2.0")
        .arg("--dir")
        .arg(&install_dir1)
        .env("HOME", &home1)
        .env("USERPROFILE", &home1)
        .env("XDG_CONFIG_HOME", home1.join(".config"))
        .env("XDG_DATA_HOME", home1.join(".local/share"))
        .env("DEVREAPER_BASE_URL", &base_url)
        .env("DEVREAPER_STUB_LOG", &log1)
        .env_remove("GITHUB_TOKEN")
        .output()
        .unwrap();
    assert!(out1.status.success(), "{}", String::from_utf8_lossy(&out1.stderr));
    assert!(install_dir1.join("devreaper").is_file());
    assert_eq!(fs::read_to_string(&cfg_path).unwrap(), "language = \"zh\"\n");
    let logged1 = fs::read_to_string(&log1).unwrap_or_default();
    assert!(
        !logged1.lines().any(|l| l == "guard install"),
        "plain config.toml must not trigger guard install: {logged1:?}"
    );

    // Case 2: existing LaunchAgent plist -> refreshes guard once.
    let sb2 = TempDir::new().unwrap();
    let home2 = sb2.path().join("home");
    let install_dir2 = sb2.path().join("bin");
    fs::create_dir_all(home2.join("Library/LaunchAgents")).unwrap();
    fs::write(
        home2.join("Library/LaunchAgents/com.devreaper.guard.plist"),
        "<plist></plist>",
    )
    .unwrap();
    let log2 = sb2.path().join("stub.log");
    let out2 = Command::new("sh")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/install.sh"))
        .arg("--version")
        .arg("v0.2.0")
        .arg("--dir")
        .arg(&install_dir2)
        .env("HOME", &home2)
        .env("USERPROFILE", &home2)
        .env("XDG_CONFIG_HOME", home2.join(".config"))
        .env("XDG_DATA_HOME", home2.join(".local/share"))
        .env("DEVREAPER_BASE_URL", &base_url)
        .env("DEVREAPER_STUB_LOG", &log2)
        .env_remove("GITHUB_TOKEN")
        .output()
        .unwrap();
    assert!(out2.status.success(), "{}", String::from_utf8_lossy(&out2.stderr));
    let logged = fs::read_to_string(&log2).unwrap();
    assert_eq!(logged.lines().filter(|l| *l == "guard install").count(), 1);
    drop(rel_tmp);
}
