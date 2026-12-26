use super::*;
use std::fs;

#[test]
fn new_clients_require_their_own_complete_integration() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let binary = resolve_devreaper_binary(home);
    for id in ["grok", "muse", "cursor"] {
        let check = || {
            collect_agent_integrations_in(home, false)
                .items
                .into_iter()
                .find(|a| a.id == id)
                .unwrap()
        };
        let initial = check();
        assert!(initial.supports_hook && initial.supports_mcp);
        assert!(!initial.detected && !initial.hook_configured);
        let result = crate::agent_setup::run_agent_setup(
            home,
            &binary,
            id,
            SetupComponents::ALL,
            false,
            false,
        )
        .unwrap();
        assert!(!result.has_errors());
        let full = check();
        assert!(
            full.detected && full.skill_up_to_date && full.hook_configured && full.mcp_configured
        );
        hooks::setup(home, id, &binary, false, true);
        let tools_only = check();
        assert!(
            tools_only.skill_up_to_date && tools_only.mcp_configured && !tools_only.hook_configured
        );
    }
}

#[test]
fn tracking_status_requires_the_plugin_and_all_active_profile_registrations() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let binary = resolve_devreaper_binary(home);
    fs::create_dir_all(home.join(".config/pi/pis/default")).unwrap();
    let profile = home.join(".dsh/profiles/desktop/cordis.patch.yml");
    fs::create_dir_all(profile.parent().unwrap()).unwrap();
    fs::write(&profile, "[]\n").unwrap();
    for id in ["opencode", "pi", "dsh"] {
        let check = || {
            collect_agent_integrations_in(home, false)
                .items
                .into_iter()
                .find(|i| i.id == id)
                .unwrap()
        };
        let tools = SetupComponents {
            hooks: false,
            ..SetupComponents::ALL
        };
        let result =
            crate::agent_setup::run_agent_setup(home, &binary, id, tools, false, false).unwrap();
        assert!(!result.has_errors());
        let client = check();
        assert!(client.detected && client.skill_installed && client.supports_hook);
        assert_eq!(client.mcp_configured, id == "opencode");
        assert!(!client.hook_configured);
        plugins::setup(home, id, &binary, false, false);
        assert!(check().hook_configured);
        if id == "dsh" {
            let edited = fs::read_to_string(&profile).unwrap().replace(
                "# END DevReaper tracking",
                "- id: ui-settings-general\n  config:\n    welcomeNoticeVersion: 2\n\n# END DevReaper tracking",
            );
            fs::write(&profile, &edited).unwrap();
            assert!(check().hook_configured);
            for dry_run in [true, false] {
                let changes = plugins::setup(home, id, &binary, dry_run, false);
                assert!(changes.iter().all(|c| c.status == "unchanged"));
                assert_eq!(fs::read_to_string(&profile).unwrap(), edited);
            }
            fs::write(&profile, "[]\n").unwrap();
            assert!(!check().hook_configured);
        }
        plugins::setup(home, id, &binary, false, true);
        assert!(!check().hook_configured);
    }
}

#[test]
fn agent_detection_avoids_path_false_positives_and_handles_large_claude_json() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();

    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::create_dir_all(home.join(".cursor")).unwrap();
    fs::create_dir_all(opencode_dir(home)).unwrap();

    // Only project path / unrelated hooks mention "devreaper" — must NOT report connected.
    fs::write(
        home.join(".claude.json"),
        r#"{"projects":{"/Users/demo/Project/devreaper":{"trust":true}},"mcpServers":{"other":{"command":"x"}}}"#,
    )
    .unwrap();
    fs::write(
        home.join(".claude/settings.json"),
        r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"echo checking devreaper repo"}]}]}}"#,
    )
    .unwrap();
    fs::write(
        home.join(".codex/config.toml"),
        "[projects.\"/Users/demo/Project/devreaper\"]\ntrust_level = \"trusted\"\n\n[mcp_servers.other]\ncommand = \"x\"\n",
    )
    .unwrap();
    fs::write(
        home.join(".cursor/mcp.json"),
        r#"{"mcpServers":{"other":{"command":"node","args":["/Users/demo/devreaper/tool.js"]}}}"#,
    )
    .unwrap();
    fs::write(
        home.join(".cursor/hooks.json"),
        r#"{"hooks":{"afterShellExecution":[{"command":"echo devreaper"}]}}"#,
    )
    .unwrap();
    fs::write(
        opencode_dir(home).join("opencode.json"),
        r#"{"mcp":{"other":{"command":["echo","devreaper"]}}}"#,
    )
    .unwrap();

    let view = collect_agent_integrations_in(home, false);
    let find = |id: &str| view.items.iter().find(|i| i.id == id).unwrap();
    assert!(!find("claude").mcp_configured);
    assert!(!find("claude").hook_configured);
    assert!(!find("codex").mcp_configured);
    assert!(find("codex").supports_hook);
    assert!(!find("codex").hook_configured);
    assert!(!find("cursor").mcp_configured);
    assert!(!find("cursor").hook_configured);
    assert!(!find("opencode").mcp_configured);
    assert!(!find("pi").detected);

    // Now write real entries, including a >256 KiB ~/.claude.json, and enable Pi.app only.
    let padding = "x".repeat(360 * 1024);
    fs::write(
        home.join(".claude.json"),
        format!(
            r#"{{"history":"{padding}","mcpServers":{{"devreaper":{{"command":"devreaper","args":["mcp"]}}}}}}"#
        ),
    )
    .unwrap();
    fs::write(
        home.join(".claude/settings.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"\"/usr/local/bin/devreaper\" hook --format claude"}]}]}}"#,
    )
    .unwrap();
    fs::write(
        home.join(".codex/config.toml"),
        "[mcp_servers.devreaper]\ncommand = \"devreaper\"\nargs = [\"mcp\"]\n",
    )
    .unwrap();
    fs::write(
        home.join(".cursor/mcp.json"),
        r#"{"mcpServers":{"devreaper":{"command":"devreaper","args":["mcp"]}}}"#,
    )
    .unwrap();
    fs::write(
        home.join(".cursor/hooks.json"),
        r#"{"hooks":{"afterShellExecution":[{"command":"\"devreaper\" hook --format cursor"}]}}"#,
    )
    .unwrap();
    fs::write(
        opencode_dir(home).join("opencode.json"),
        r#"{"mcp":{"devreaper":{"type":"local","command":["devreaper","mcp"]}}}"#,
    )
    .unwrap();

    let binary = resolve_devreaper_binary(home);
    assert!(
        !hooks::configured(home, "cursor", &binary),
        "one old event is incomplete"
    );
    hooks::setup(home, "cursor", &binary, false, false);
    let setup = hooks::setup(home, "codex", &binary, false, false);
    assert_eq!(setup.status, "updated");
    let view2 = collect_agent_integrations_in(home, true);
    let find2 = |id: &str| view2.items.iter().find(|i| i.id == id).unwrap();
    assert!(find2("claude").mcp_configured);
    assert!(find2("claude").hook_configured);
    assert!(find2("codex").mcp_configured);
    assert!(find2("codex").hook_configured);
    assert!(find2("cursor").mcp_configured);
    assert!(find2("cursor").hook_configured);
    assert!(find2("opencode").mcp_configured);
    assert!(find2("pi").detected);
    assert_eq!(
        find2("pi").skill_path,
        pi_skill_file(home, true).display().to_string()
    );
}
