use chrono::Utc;
use devreaper::cleaner::QuarantineStore;
use devreaper::domain::{CleanItem, CleanTargetKind};
use std::io::Write as _;
use std::sync::Arc;
use std::{fs, path::Path};
use tempfile::tempdir;

fn sample(dir: &Path, name: &str) -> CleanItem {
    let path = dir.join(name);
    fs::write(&path, name).unwrap();
    CleanItem {
        id: "id123456".into(),
        name: name.into(),
        kind: CleanTargetKind::Tmp,
        path,
        reason: "test".into(),
        needs_dep_backup: false,
        size_bytes: name.len() as u64,
    }
}

#[test]
fn offline_payload_is_recoverable_and_never_counted_as_freed() {
    let home = tempdir().unwrap();
    let store = QuarantineStore::new(home.path().join("vault"));
    let item = sample(home.path(), "original");
    let q = store.quarantine_item(&item, 12, Utc::now()).unwrap();
    let offline = home.path().join("offline");
    fs::rename(&q.payload_path, &offline).unwrap();
    assert!(store.list_items().is_empty());
    assert!(store.restore_item(&q.id, false).is_err());
    assert!(store.purge_one(&q.id, "test", false).is_err());
    assert_eq!(store.purge_all(false).freed_bytes, 0);
    fs::rename(offline, &q.payload_path).unwrap();
    assert_eq!(store.list_items().len(), 1);
    store.restore_item(&q.id, false).unwrap();
    assert_eq!(fs::read_to_string(&item.path).unwrap(), "original");
}

#[test]
fn resolving_quarantine_records_requires_a_unique_nonempty_match() {
    let dir = tempdir().unwrap();
    let store = QuarantineStore::new(dir.path().join("vault"));
    let now = Utc::now();
    let first = store
        .quarantine_item(&sample(dir.path(), "one"), 12, now)
        .unwrap();
    assert!(store.resolve_item("").is_err());
    assert_eq!(store.resolve_item(&first.id[..10]).unwrap().id, first.id);
    store
        .quarantine_item(&sample(dir.path(), "two"), 12, now)
        .unwrap();
    assert!(store.resolve_item(&first.id[..10]).is_err());
    assert_eq!(store.resolve_item(&first.id).unwrap().name, "one");
    assert_eq!(store.list_items().len(), 2);
}

#[test]
fn invalid_expiry_cannot_move_a_file_without_a_record() {
    let dir = tempdir().unwrap();
    let store = QuarantineStore::new(dir.path().join("vault"));
    let item = sample(dir.path(), "original");
    assert!(store.quarantine_item(&item, u64::MAX, Utc::now()).is_err());
    assert_eq!(fs::read_to_string(&item.path).unwrap(), "original");
    assert!(store.list_items().is_empty());
}

#[test]
fn purge_refuses_inventory_changes_and_removes_only_the_confirmed_list() {
    let home = tempdir().unwrap();
    let store = QuarantineStore::new(home.path().join("vault"));
    let now = Utc::now();
    let a = store
        .quarantine_item(&sample(home.path(), "one"), 12, now)
        .unwrap();
    let b = store
        .quarantine_item(&sample(home.path(), "two"), 12, now)
        .unwrap();
    let refused = store.purge_confirmed(std::slice::from_ref(&a.id), false);
    assert_eq!(refused.errors.len(), 1);
    assert_eq!(refused.freed_bytes, 0);
    assert!(a.payload_path.exists() && b.payload_path.exists());
    let result = store.purge_confirmed(&[b.id, a.id], false);
    assert_eq!(result.purged_count, 2);
    assert_eq!(result.freed_bytes, 6);
}

#[test]
fn vault_api_lists_every_item_and_rejects_unreviewed_purge_requests() {
    use devreaper::{mcp::McpServer, session::SessionStore};
    use serde_json::json;
    let home = tempdir().unwrap();
    let store = QuarantineStore::new(home.path().join("vault"));
    let now = Utc::now();
    for n in 0..101 {
        store
            .quarantine_item(&sample(home.path(), &format!("item-{n}")), 12, now)
            .unwrap();
    }
    let sessions = SessionStore::new(home.path().join("sessions"));
    let mut server = McpServer::new(sessions, store.clone());
    let view = server.call_tool("get_live_state", &json!({"include_sessions":false}));
    let items = view["structuredContent"]["quarantine_items"]
        .as_array()
        .unwrap();
    assert_eq!(items.len(), 101);
    let ids: Vec<_> = items.iter().map(|item| &item["id"]).collect();
    let entry = json!({"id": ids[0], "volume_key": "wrong-volume"});
    for args in [
        json!({"items":[]}),
        json!({"items":[{"id":ids[0]}]}),
        json!({"items":[entry, entry]}),
        json!({"items":[entry], "id":ids[0]}),
        json!({"items":[entry], "volume_key":"other"}),
        json!({"items":[entry]}),
    ] {
        assert_eq!(
            server.call_tool("restore_quarantine", &args)["isError"],
            true
        );
    }
    for args in [
        json!({"all":true, "confirm_permanent":true}),
        json!({"all":true, "confirm_permanent":true,"expected_ids": &ids[1..]}),
        json!({"id":"", "confirm_permanent":true}),
        json!({"id": &ids[0].as_str().unwrap()[..10], "confirm_permanent":true}),
    ] {
        assert_eq!(server.call_tool("purge_quarantine", &args)["isError"], true);
    }
    assert_eq!(store.list_items().len(), 101);
}

#[test]
fn vault_view_reports_new_occupants_without_overwriting_either_version() {
    use devreaper::{mcp::McpServer, session::SessionStore};
    use serde_json::json;

    let home = tempdir().unwrap();
    let store = QuarantineStore::new(home.path().join("vault"));
    let item = sample(home.path(), "rebuilt");
    let q = store.quarantine_item(&item, 12, Utc::now()).unwrap();
    let mut server = McpServer::new(SessionStore::new(home.path().join("sessions")), store);
    let occupied = |server: &mut McpServer| {
        let view = server.call_tool("get_live_state", &json!({"include_sessions":false}));
        view["structuredContent"]["quarantine_items"][0]["original_occupied"]
            .as_bool()
            .unwrap()
    };
    fs::write(&item.path, b"new").unwrap();
    assert!(occupied(&mut server));
    let blocked = server.call_tool("restore_quarantine", &json!({"id":q.id}));
    assert_eq!(blocked["isError"], true);
    assert_eq!(fs::read(&item.path).unwrap(), b"new");
    assert_eq!(fs::read(&q.payload_path).unwrap(), b"rebuilt");
    fs::rename(&item.path, home.path().join("moved")).unwrap();
    assert!(!occupied(&mut server));
}

#[test]
fn legacy_record_tracks_current_payload_device_and_ignores_reused_id() {
    let home = tempdir().unwrap();
    let root = home.path().join("vault");
    let store = QuarantineStore::new(root.clone());
    let item = sample(home.path(), "remounted");
    let q = store.quarantine_item(&item, 12, Utc::now()).unwrap();
    let old = q.dev_id.wrapping_add(1);
    let mut legacy = q.clone();
    legacy.dev_id = old;
    let record = root.join("records").join(format!("{}.json", q.id));
    fs::write(&record, serde_json::to_vec(&legacy).unwrap()).unwrap();
    assert_eq!(store.list_items()[0].dev_id, q.dev_id);
    assert_eq!(store.purge_emergency(Some(old), 1, false).purged_count, 0);
    assert!(q.payload_path.is_file());

    let mut wrong = serde_json::to_value(&legacy).unwrap();
    wrong["volume_uuid"] = serde_json::json!("other-drive");
    fs::write(&record, serde_json::to_vec(&wrong).unwrap()).unwrap();
    assert!(store.list_items().is_empty());
    assert!(store.purge_one(&q.id, "test", false).is_err());
    assert!(store.restore_item(&q.id, false).is_err());
    assert!(q.payload_path.is_file() && record.is_file());

    fs::write(record, serde_json::to_vec(&legacy).unwrap()).unwrap();
    store.restore_item(&q.id, false).unwrap();
    assert_eq!(fs::read_to_string(&item.path).unwrap(), "remounted");
}

#[test]
fn reconcile_removes_only_orphan_pending_and_lists_offline_records_unavailable() {
    let home = tempdir().unwrap();
    let root = home.path().join("vault");
    let store = QuarantineStore::new(root.clone());
    let records = root.join("records");
    let payloads = root.join("payloads");

    // 1. pending=true, payload absent, parent online, original exists -> reconciled
    fs::create_dir_all(&payloads).unwrap();
    fs::create_dir_all(&records).unwrap();
    let pending_id = "pending-orphan-1";
    let orphan_rec = serde_json::json!({
        "id": pending_id,
        "kind": "tmp",
        "name": "orphan",
        "original_path": home.path().join("still-here"),
        "payload_path": payloads.join(pending_id),
        "dev_id": 0,
        "size_bytes": 10,
        "reason": "test",
        "quarantined_at": Utc::now(),
        "expires_at": Utc::now(),
        "pending": true,
    });
    fs::write(home.path().join("still-here"), b"keep").unwrap();
    fs::write(
        records.join(format!("{pending_id}.json")),
        serde_json::to_vec(&orphan_rec).unwrap(),
    )
    .unwrap();

    // 2. pending=false, payload parent offline (nonexistent mount dir) -> NOT deleted, in list_unavailable
    let offline_id = "offline-vol-1";
    let offline_rec = serde_json::json!({
        "id": offline_id,
        "kind": "tmp",
        "name": "offline-item",
        "original_path": home.path().join("offline-orig"),
        "payload_path": home.path().join("unmounted-volume").join(".devreaper-quarantine").join(offline_id),
        "dev_id": 0,
        "size_bytes": 42,
        "reason": "test",
        "quarantined_at": Utc::now(),
        "expires_at": Utc::now(),
        "pending": false,
    });
    fs::write(
        records.join(format!("{offline_id}.json")),
        serde_json::to_vec(&offline_rec).unwrap(),
    )
    .unwrap();

    assert_eq!(store.reconcile_pending_records(), 1);
    assert!(!records.join(format!("{pending_id}.json")).exists());
    assert!(records.join(format!("{offline_id}.json")).exists());
    assert_eq!(store.reconcile_pending_records(), 0);

    let unavailable = store.list_unavailable();
    assert_eq!(unavailable.len(), 1);
    assert_eq!(unavailable[0].id, offline_id);
    assert_eq!(unavailable[0].size_bytes, 42);
    assert!(records.join(format!("{offline_id}.json")).exists());
}

#[test]
fn restore_with_rename_conflict_restores_beside_original_without_overwriting() {
    let home = tempdir().unwrap();
    let store = QuarantineStore::new(home.path().join("vault"));
    let item = sample(home.path(), "clash");
    let q = store.quarantine_item(&item, 12, Utc::now()).unwrap();
    fs::write(&item.path, b"new occupant").unwrap();
    fs::write(home.path().join("clash.restored"), b"first").unwrap();

    let restored = store
        .restore_item_with_options(&q.id, false, None, true)
        .unwrap();
    assert_eq!(
        restored.original_path,
        fs::canonicalize(home.path()).unwrap().join("clash.restored-2")
    );
    assert_eq!(fs::read(&restored.original_path).unwrap(), b"clash");
    assert_eq!(fs::read(&item.path).unwrap(), b"new occupant");
    assert_eq!(fs::read(home.path().join("clash.restored")).unwrap(), b"first");
    assert!(store.list_items().is_empty());
}

// Simulates a process killed mid-move in two crash windows:
// stage 1 = after writing the pending record, before rename;
// stage 2 = after rename, before writing pending:false.
#[test]
fn quarantine_crash_helper_stage() {
    let Ok(dir) = std::env::var("DR_CRASH_TEST_DIR") else {
        return;
    };
    let stage: u32 = std::env::var("DR_CRASH_TEST_STAGE")
        .unwrap_or_default()
        .parse()
        .unwrap_or(0);
    if stage == 0 {
        return;
    }
    let root = Path::new(&dir);
    let item = sample(root, "crash-payload");
    fs::create_dir_all(root.join("vault").join("records")).unwrap();
    fs::create_dir_all(root.join("vault").join("payloads")).unwrap();
    let payload = root.join("vault").join("payloads").join(&item.id);
    let mut qi = devreaper::domain::QuarantineItem {
        id: item.id.clone(),
        kind: item.kind,
        name: item.name.clone(),
        original_path: item.path.clone(),
        payload_path: payload.clone(),
        dev_id: item.path.metadata().map(|m| m.len() as u64).unwrap_or(0),
        size_bytes: item.size_bytes,
        reason: "test".into(),
        quarantined_at: Utc::now(),
        expires_at: Utc::now() + chrono::Duration::hours(1),
    };
    qi.dev_id = std::os::unix::fs::MetadataExt::dev(&fs::metadata(&item.path).unwrap());
    let rec = serde_json::json!({
        "id": qi.id,
        "kind": qi.kind,
        "name": qi.name,
        "original_path": qi.original_path,
        "payload_path": qi.payload_path,
        "dev_id": qi.dev_id,
        "size_bytes": qi.size_bytes,
        "reason": qi.reason,
        "quarantined_at": qi.quarantined_at,
        "expires_at": qi.expires_at,
        "pending": true,
    });
    fs::write(
        root.join("vault").join("records").join(format!("{}.json", item.id)),
        serde_json::to_vec(&rec).unwrap(),
    )
    .unwrap();
    if stage >= 2 {
        fs::rename(&item.path, &payload).unwrap();
    }
    std::io::stdout().flush().ok();
    // Block until the parent kills us with SIGKILL (or timeout as fallback).
    std::thread::sleep(std::time::Duration::from_secs(30));
}

#[test]
fn sigkill_between_record_and_rename_never_loses_or_orphans_data() {
    for stage in [1u32, 2] {
        let home = tempdir().unwrap();
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "quarantine_crash_helper_stage",
            "--nocapture",
        ])
        .env("DR_CRASH_TEST_DIR", home.path())
        .env("DR_CRASH_TEST_STAGE", stage.to_string())
        .stdout(std::process::Stdio::null());
        let mut child = cmd.spawn().unwrap();
        // Wait until the helper has completed the stage and entered sleep.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let rec_path = home
            .path()
            .join("vault")
            .join("records")
            .join("id123456.json");
        loop {
            let payload_moved = home
                .path()
                .join("vault")
                .join("payloads")
                .join("id123456")
                .exists();
            if rec_path.exists() && (stage == 1 || payload_moved) {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "helper stage timeout");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        child.kill().unwrap();
        let _ = child.wait();

        let store = QuarantineStore::new(home.path().join("vault"));
        if stage == 1 {
            assert_eq!(store.list_items().len(), 0);
            assert!(home.path().join("crash-payload").exists());
            assert!(store.list_unavailable().is_empty());
            assert!(!rec_path.exists());
        } else {
            // Payload was moved; record is durable. It must stay visible and restorable.
            assert_eq!(store.list_items().len(), 1);
            let restored = store.restore_item("id123456", false).unwrap();
            assert_eq!(fs::read(&restored.original_path).unwrap(), b"crash-payload");
        }
    }
}

#[test]
fn concurrent_quarantine_moves_and_read_reconciliation_never_race() {
    let home = tempdir().unwrap();
    let store = Arc::new(QuarantineStore::new(home.path().join("vault")));
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reader_store = Arc::clone(&store);
    let reader_stop = Arc::clone(&stop);
    let reader = std::thread::spawn(move || {
        while !reader_stop.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = reader_store.list_items();
            let _ = reader_store.list_unavailable();
            let _ = reader_store.reconcile_pending_records();
        }
    });

    let mut handles = Vec::new();
    for t in 0..4 {
        let s = Arc::clone(&store);
        let root = home.path().to_path_buf();
        handles.push(std::thread::spawn(move || {
            for i in 0..25 {
                let name = format!("t{t}-item-{i}");
                let item = sample(&root, &name);
                let q = s.quarantine_item(&item, 12, Utc::now()).unwrap();
                assert!(s.restore_item(&q.id, false).is_ok());
                assert_eq!(fs::read(&item.path).unwrap(), name.as_bytes());
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    reader.join().unwrap();
    assert_eq!(store.list_items().len(), 0);
    assert_eq!(store.reconcile_pending_records(), 0);
}
