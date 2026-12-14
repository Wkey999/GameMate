use super::*;

#[test]
fn tools_desktop_output_exact_id_terminal_complete_unicode_and_empty() {
    for state in [TaskState::Succeeded, TaskState::Failed, TaskState::Cancelled, TaskState::Expired, TaskState::Running, TaskState::AwaitingCallback] {
        let mut gate = ActionGate::default();
        let id = gate.register(request(Agent::Codex), &ExternalAgentsConfig::default(), &registry(), 0).unwrap();
        assert!(gate.agent_task_output(&id).is_none());
        gate.execution(&id).unwrap();
        assert!(gate.agent_task_output(&id).is_none());
        let raw = format!("# 合成正文 🌏\r\n{}\n末尾", "多行完整结果\n".repeat(800));
        gate.finish_deferred(&id, ExecutionResult { state, output: raw.as_bytes().to_vec() }, 1);
        let output = gate.agent_task_output(&id);
        if matches!(state, TaskState::Succeeded | TaskState::Failed) {
            assert_eq!(output.unwrap(), bounded_utf8(raw.as_bytes()));
        } else { assert!(output.is_none()); }
        for bad in ["", "unknown", &id[..id.len()-1], &format!("{id} "), "../task"] {
            assert!(gate.agent_task_output(bad).is_none());
        }
    }
    for raw in ["", " \r\n\t"] {
        let mut gate = ActionGate::default();
        let id = gate.register(request(Agent::Codex), &ExternalAgentsConfig::default(), &registry(), 0).unwrap();
        gate.execution(&id).unwrap();
        gate.finish_deferred(&id, ExecutionResult { state: TaskState::Succeeded, output: raw.as_bytes().to_vec() }, 1);
        assert!(gate.agent_task_output(&id).is_none());
    }
}

#[test]
fn tools_desktop_output_masks_known_and_typical_secrets_preserves_plain_text_and_bound() {
    let plain = "# NBA 合成日报\r\n第一行 🌏\n<script>这仍是纯文本</script>\n";
    assert_eq!(redact_output(plain, &[]), plain);
    let raw = format!("{plain}known-synthetic-credential\nAuthorization: Bearer abc123\n{{\"api_key\":\"example\"}}\npassword=hunter2\nsk-synthetic123456\nghp_synthetic12345\neyJhbGciOiJub25lIn0.eyJzdWIiOiJmaXh0dXJlIn0.signature\n-----BEGIN PRIVATE KEY-----\nprivate-body\n-----END PRIVATE KEY-----\n保留末行\n");
    let protected = redact_output(&raw, &["known-synthetic-credential".into()]);
    assert!(protected.starts_with(plain) && protected.ends_with("保留末行\n"));
    assert_eq!(protected.lines().count(), raw.lines().count());
    for secret in ["known-synthetic-credential", "abc123", "example", "hunter2", "synthetic123", "eyJ", "private-body"] { assert!(!protected.contains(secret), "{secret}"); }
    let raw = format!("{}ghp_synthetic12345", "中".repeat(OUTPUT_LIMIT));
    let protected = redact_output(&raw, &[]);
    assert!(protected.len() <= OUTPUT_LIMIT && protected.is_char_boundary(protected.len()));
}

#[test]
fn tools_saved_output_requires_successful_registration_and_strict_desktop_file() {
    let root = fixture_dir();
    let desktop = root.join("redirected-desktop"); std::fs::create_dir(&desktop).unwrap();
    let outside = root.join("redirected-desktop-other"); std::fs::create_dir(&outside).unwrap();
    let mut gate = ActionGate { desktop: Some(desktop.clone()), ..Default::default() };
    let mut req = request(Agent::Codex); req.export_to_desktop = true;
    let id = gate.register(req, &ExternalAgentsConfig::default(), &registry(), 0).unwrap();
    assert!(gate.saved_output_path(&id).is_none());
    gate.resolve(&id, true, 1).unwrap(); gate.execution(&id).unwrap();
    gate.finish_deferred(&id, ExecutionResult { state: TaskState::Succeeded, output: b"# synthetic".to_vec() }, 2);
    assert!(gate.saved_output_path(&id).is_none());
    gate.save_export_sync(&id, 3);
    let path = gate.saved_output_path(&id).unwrap();
    assert_eq!(validate_saved_output(&path, &desktop).unwrap(), path.canonicalize().unwrap());
    assert!(gate.saved_output_path("unknown").is_none());
    assert!(gate.saved_output_path(path.to_str().unwrap()).is_none());
    for bad in [outside.join("outside.md"), desktop.join("bad.exe"), desktop.join("directory.md"), desktop.join("missing.md")] {
        if bad.ends_with("directory.md") { std::fs::create_dir(&bad).unwrap(); }
        else if !bad.ends_with("missing.md") { std::fs::write(&bad, b"fixture").unwrap(); }
        assert!(validate_saved_output(&bad, &desktop).is_err());
    }
    assert!(validate_saved_output(&desktop.join("../redirected-desktop-other/outside.md"), &desktop).is_err());
    assert!(validate_saved_output(Path::new("relative.md"), &desktop).is_err());
    gate.entries[0].task.state = TaskState::Failed;
    assert!(gate.saved_output_path(&id).is_none());
    std::fs::remove_file(&path).unwrap();
    assert!(validate_saved_output(&path, &desktop).is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(windows)]
fn fixture_junction(link: &Path, target: &Path) {
    // Create a real mount-point reparse fixture without elevation, a shell or external tools.
    use std::{ffi::c_void, os::windows::ffi::OsStrExt};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(name: *const u16, access: u32, share: u32, security: *mut c_void, disposition: u32, flags: u32, template: *mut c_void) -> *mut c_void;
        fn DeviceIoControl(handle: *mut c_void, code: u32, input: *const u8, input_len: u32, output: *mut u8, output_len: u32, returned: *mut u32, overlapped: *mut c_void) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    std::fs::create_dir(link).unwrap();
    let target = target.canonicalize().unwrap().to_string_lossy().trim_start_matches(r"\\?\").to_owned();
    let substitute = format!(r"\??\{target}").encode_utf16().collect::<Vec<_>>();
    let print = target.encode_utf16().collect::<Vec<_>>();
    let mut buffer = Vec::new();
    buffer.extend(0xA0000003u32.to_le_bytes());
    buffer.extend((8u16 + ((substitute.len() + print.len() + 2) * 2) as u16).to_le_bytes());
    buffer.extend(0u16.to_le_bytes());
    buffer.extend(0u16.to_le_bytes());
    buffer.extend(((substitute.len() * 2) as u16).to_le_bytes());
    buffer.extend((((substitute.len() + 1) * 2) as u16).to_le_bytes());
    buffer.extend(((print.len() * 2) as u16).to_le_bytes());
    for unit in substitute.into_iter().chain([0]).chain(print).chain([0]) { buffer.extend(unit.to_le_bytes()); }
    let link = link.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    unsafe {
        let handle = CreateFileW(link.as_ptr(), 0x40000000, 7, std::ptr::null_mut(), 3, 0x02200000, std::ptr::null_mut());
        assert_ne!(handle as isize, -1, "{}", std::io::Error::last_os_error());
        let mut returned = 0;
        let ok = DeviceIoControl(handle, 0x000900A4, buffer.as_ptr(), buffer.len() as u32, std::ptr::null_mut(), 0, &mut returned, std::ptr::null_mut());
        let error = std::io::Error::last_os_error();
        CloseHandle(handle);
        assert_ne!(ok, 0, "{error}");
    }
}

#[test]
fn tools_saved_output_rejects_real_link_parents_and_desktop_reparse_root() {
    let root = fixture_dir();
    let desktop = root.join("desktop"); std::fs::create_dir(&desktop).unwrap();
    let real = desktop.join("real"); std::fs::create_dir(&real).unwrap();
    std::fs::write(real.join("fixture.md"), b"fixture").unwrap();
    let link = desktop.join("linked");
    #[cfg(windows)] fixture_junction(&link, &real);
    #[cfg(not(windows))] std::os::unix::fs::symlink(&real, &link).unwrap();
    assert!(validate_saved_output(&link.join("fixture.md"), &desktop).is_err());
    assert!(validate_saved_output(&link.join("fixture.md"), &link).is_err());
    #[cfg(not(windows))] {
        let file_link = desktop.join("file.md");
        std::os::unix::fs::symlink(real.join("fixture.md"), &file_link).unwrap();
        assert!(validate_saved_output(&file_link, &desktop).is_err());
    }
    #[cfg(windows)] std::fs::remove_dir(&link).unwrap();
    #[cfg(not(windows))] std::fs::remove_file(&link).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn tools_permission_defaults_six_argv_modes_and_all_guided_dispatches_are_l1() {
    let mut config: ExternalAgentsConfig = serde_json::from_str("{}").unwrap();
    assert_eq!(config.permission_mode, AgentPermissionMode::ReadOnly);
    let registry = registry();
    let task = "检查夹具； $(not-a-command) \"literal\"";
    for mode in [AgentPermissionMode::ReadOnly, AgentPermissionMode::GuidedWrite] {
        config.permission_mode = mode;
        for agent in Agent::ALL {
            let req = AgentRequest { agent, task: task.into(), export_to_desktop: false, model: None, target: None };
            let invocation = registry.invocation(&req, &config, "fixture").unwrap();
            let mut expected = registry.invocation(&req, &ExternalAgentsConfig::default(), "fixture").unwrap().args;
            if mode == AgentPermissionMode::GuidedWrite {
                if agent == Agent::Codebuddy { expected[5] = "acceptEdits".into(); }
                if agent == Agent::Doubao { expected[5] = "always_allow".into(); }
                if agent == Agent::Antigravity { expected[5] = "accept-edits".into(); }
                if agent == Agent::Codex { expected[3] = "workspace-write".into(); }
            }
            assert_eq!(invocation.args, expected, "only the permission value may change in preset argv");
            let arg = if agent == Agent::Codebuddy { if mode == AgentPermissionMode::ReadOnly { "plan" } else { "acceptEdits" } }
                else if agent == Agent::Doubao { if mode == AgentPermissionMode::ReadOnly { "ask_risky" } else { "always_allow" } }
                else if agent == Agent::Antigravity { if mode == AgentPermissionMode::ReadOnly { "plan" } else { "accept-edits" } }
                else if agent == Agent::Codex { if mode == AgentPermissionMode::ReadOnly { "read-only" } else { "workspace-write" } } else { "" };
            if !arg.is_empty() { assert!(invocation.args.iter().any(|a| a == arg)); }
            assert_eq!(invocation.args.iter().filter(|a| a.as_str() == task).count(), 1);
            let mut gate = ActionGate::default();
            let id = gate.register(req, &config, &registry, 10).unwrap();
            if mode == AgentPermissionMode::GuidedWrite || agent.approval() == ApprovalLevel::L1 {
                assert_eq!(gate.tasks()[0].approval, ApprovalLevel::L1);
                assert!(gate.execution(&id).is_none());
                gate.resolve(&id, false, 11).unwrap();
                assert!(gate.execution(&id).is_none());
            }
        }
    }
    config.permission_mode = AgentPermissionMode::ReadOnly;
    let mut gate = ActionGate::default();
    let id = gate.register(request(Agent::Codex), &config, &registry, 0).unwrap();
    config.permission_mode = AgentPermissionMode::GuidedWrite;
    let (invocation, _) = gate.execution(&id).unwrap();
    assert_eq!(invocation.args[3], "read-only", "registered argv cannot gain write access after settings change");
    assert_eq!(gate.tasks()[0].approval, ApprovalLevel::L0);
}

#[test]
fn tools_read_only_plan_permission_refusal_cannot_export_or_claim_success() {
    let mut gate = ActionGate::default();
    let mut req = request(Agent::Codebuddy); req.export_to_desktop = true;
    let id = gate.register(req, &ExternalAgentsConfig::default(), &registry(), 0).unwrap();
    gate.resolve(&id, true, 1).unwrap(); gate.execution(&id).unwrap();
    gate.finish_deferred(&id, ExecutionResult { state: TaskState::Succeeded, output: b"Plan mode: permission denied, cannot write files".to_vec() }, 2);
    assert_eq!(gate.tasks()[0].state, TaskState::Failed);
    assert_eq!(gate.tasks()[0].summary.as_deref(), Some(READ_ONLY_GUIDANCE));
    assert!(gate.take_export(&id, 3).is_none());
    assert!(gate.tasks()[0].output_path.is_none());
    assert!(!read_only_refusal(b"Plan mode: here is a complete report"));
    assert!(!read_only_refusal(b"permission denied by a remote website"));
}

#[test]
fn tools_musicdl_install_is_fixed_argv_shared_l1_and_reject_expire_cancel_never_execute() {
    let dir = fixture_dir(); let python = dir.join("python.exe"); std::fs::write(&python, []).unwrap();
    let invocation = media::musicdl_install_invocation(&python).unwrap();
    assert_eq!(invocation.executable, python);
    assert_eq!(invocation.args, ["-m", "pip", "install", "musicdl"]);
    for bad in ["python.exe", "C:/not-python.cmd", "C:/python.exe & echo bad"] { assert!(media::musicdl_install_invocation(Path::new(bad)).is_err()); }
    let mut gate = ActionGate::default();
    let id = gate.register_musicdl_install(&python, 0).unwrap();
    assert_eq!(gate.pending().unwrap().kind.as_deref(), Some("musicdl_install"));
    assert_eq!(gate.pending().unwrap().expires_at_ms, 120_000);
    assert!(gate.register_musicdl("other".into(), 1).is_err());
    assert!(gate.resolve_musicdl(&id, false, 1).unwrap().is_none());
    let id = gate.register_musicdl_install(&python, 0).unwrap();
    assert!(gate.resolve_musicdl(&id, true, 120_000).is_err());
    let id = gate.register_musicdl_install(&python, 0).unwrap(); gate.cancel(&id).unwrap();
    assert!(gate.resolve_musicdl(&id, true, 1).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
use std::sync::{Mutex, OnceLock};

pub(crate) fn fixture_dir() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "gamemate-tool-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
pub(crate) fn registry() -> ToolRegistry {
    let dir = fixture_dir();
    for name in ["codebuddy", "doubao", "agy", "codex", "orca", "goose", "opencode", "openclaw", "pwsh"] {
        std::fs::write(dir.join(format!("{name}.exe")), []).unwrap();
    }
    ToolRegistry::from_path(&std::env::join_paths([&dir]).unwrap())
}
fn request(agent: Agent) -> AgentRequest {
    AgentRequest {
        agent,
        export_to_desktop: false,
        task: "检查 Synthetic ABC\n第二行".into(),
        model: None,
        target: None,
    }
}

#[test]
fn preset_argv_is_closed_and_task_is_exactly_one_value() {
    let registry = registry();
    let cfg = ExternalAgentsConfig::default();
    let task = "查 A \"B C\" 'D'\n$env:X; $(exit 9) ` & | < > --model malicious";
    for agent in Agent::ALL {
        let mut req = request(agent);
        req.task = task.into();
        let invocation = registry.invocation(&req, &cfg, "fixture-id").unwrap();
        assert_eq!(invocation.args.iter().filter(|a| *a == task).count(), 1);
        assert!(invocation.executable.is_absolute());
        match agent {
            Agent::Codebuddy => assert_eq!(
                invocation.args,
                [
                    "-p",
                    task,
                    "--output-format",
                    "text",
                    "--permission-mode",
                    "plan",
                    "--model",
                    "hy4flash-free"
                ]
            ),
            Agent::Doubao => assert_eq!(
                invocation.args,
                [
                    "-p",
                    task,
                    "--output-format",
                    "text",
                    "--permission-mode",
                    "ask_risky"
                ]
            ),
            Agent::Antigravity => assert_eq!(
                invocation.args,
                [
                    "--print",
                    task,
                    "--output-format",
                    "text",
                    "--mode",
                    "plan",
                    "--sandbox",
                    "--print-timeout",
                    "300s"
                ]
            ),
            Agent::Codex => assert_eq!(
                invocation.args,
                ["exec", "--skip-git-repo-check", "--sandbox", "read-only", "--", task]
            ),
            Agent::Orca => {
                assert_eq!(invocation.args[3], "bot:龙娘的后端构建");
                assert_eq!(invocation.args[7], "GameMate fixture-id");
            }
            Agent::Goose => assert_eq!(invocation.args,["run", "--no-session", "--text", task]),
            Agent::Opencode => assert_eq!(invocation.args,["run", task]),
            Agent::Custom => unreachable!("builtins only"),
            Agent::Openclaw => assert_eq!(invocation.args,["agent", "--agent", "main", "--message", task]),
        }
        for bad in ["--help", " \n--dangerously-bypass", "\0"] {
            req.task = bad.into();
            assert!(registry.invocation(&req, &cfg, "id").is_err());
        }
        req.task = task.into();
        for bad in ["--model", "a --x", "bot:other", "a;exit", "../x", "a\nb"] {
            req.model = Some(bad.into());
            assert!(registry.invocation(&req, &cfg, "id").is_err());
            req.model = None;
            req.target = Some(bad.into());
            assert!(registry.invocation(&req, &cfg, "id").is_err());
            req.target = None;
        }
    }
    let dir = fixture_dir();
    std::fs::write(dir.join("codex.cmd"), []).unwrap();
    assert!(
        ToolRegistry::from_path(&std::env::join_paths([dir]).unwrap())
            .statuses()
            .iter()
            .all(|d| !d.available)
    );
}

#[test]
fn orca_fullwidth_parentheses_are_one_bot_value_and_model_rules_stay_strict() {
    let registry = registry();
    let cfg = ExternalAgentsConfig {
        orca_default_target: "Gemini（主控）".into(),
        ..Default::default()
    };
    cfg.validate().unwrap();
    let mut req = request(Agent::Orca);
    for target in [None, Some("Gemini（主控）".into())] {
        req.target = target;
        let invocation = registry.invocation(&req, &cfg, "id").unwrap();
        assert_eq!(invocation.args.len(), 10);
        assert_eq!(invocation.args[2..4], ["--to", "bot:Gemini（主控）"]);
        assert_eq!(
            invocation
                .args
                .iter()
                .filter(|a| a.starts_with("bot:"))
                .count(),
            1
        );
    }
    let long = "a".repeat(161);
    let unicode_long = "中".repeat(54);
    for bad in [
        "",
        "-Gemini（主控）",
        "a\0b",
        "Gemini(主控)",
        "a b",
        "bot:other",
        "a;exit",
        "a&b",
        "a|b",
        "a<b",
        "a>b",
        "a$b",
        "a`b",
        "a\"b",
        "a'b",
        "a\nb",
        "a\\b",
        "../x",
        &long,
        &unicode_long,
    ] {
        req.target = Some(bad.into());
        assert_eq!(
            registry.invocation(&req, &cfg, "id").unwrap_err(),
            "agent_invalid_option",
            "{bad:?}"
        );
        let bad_cfg = ExternalAgentsConfig {
            orca_default_target: bad.into(),
            ..cfg.clone()
        };
        assert_eq!(bad_cfg.validate(), Err("agent_invalid_option"), "{bad:?}");
    }
    req.target = None;
    for bad in [
        "hy4（flash）",
        "hy4(flash)",
        "--model",
        "a b",
        "a;exit",
        "a\0b",
        "",
        &long,
    ] {
        let bad_cfg = ExternalAgentsConfig {
            codebuddy_model: bad.into(),
            ..cfg.clone()
        };
        assert_eq!(bad_cfg.validate(), Err("agent_invalid_option"));
        req.model = Some(bad.into());
        assert!(registry.invocation(&req, &cfg, "id").is_err());
    }
    req.model = None;
    req.target = Some("Gemini（主控）".into());
    for agent in [Agent::Codebuddy, Agent::Antigravity, Agent::Codex] {
        req.agent = agent;
        assert!(registry.invocation(&req, &cfg, "id").is_err());
    }
    assert!(
        ExternalAgentsConfig {
            orca_default_target: "a".repeat(160),
            ..cfg
        }
        .validate()
        .is_ok()
    );
}

#[test]
fn isolated_path_prefers_pwsh_then_powershell_and_requires_exe_host() {
    let scripts = fixture_dir();
    let preferred = fixture_dir();
    // Even when powershell occurs earlier in PATH, pwsh must win globally.
    std::fs::write(scripts.join("orca.ps1"), []).unwrap();
    std::fs::write(scripts.join("powershell.exe"), []).unwrap();
    std::fs::write(preferred.join("pwsh.exe"), []).unwrap();
    let path = std::env::join_paths([&scripts, &preferred]).unwrap();
    let cfg = ExternalAgentsConfig::default();
    let req = request(Agent::Orca);
    let both = ToolRegistry::from_path(&path);
    let invocation = both.invocation(&req, &cfg, "id").unwrap();
    assert_eq!(invocation.executable, preferred.join("pwsh.exe"));
    assert_eq!(
        &invocation.args[..5],
        [
            "-NoProfile",
            "-NonInteractive",
            "-File",
            scripts.join("orca.ps1").to_str().unwrap(),
            "--"
        ]
    );
    let fallback = ToolRegistry::from_path(&std::env::join_paths([&scripts]).unwrap());
    assert_eq!(
        fallback.invocation(&req, &cfg, "id").unwrap().executable,
        scripts.join("powershell.exe")
    );
    for registry in [&both, &fallback] {
        assert!(
            registry
                .statuses()
                .iter()
                .find(|d| d.agent == Agent::Orca)
                .unwrap()
                .available
        );
    }
    std::fs::remove_file(scripts.join("powershell.exe")).unwrap();
    for name in ["pwsh.ps1", "powershell.ps1", "pwsh.cmd", "powershell.cmd"] {
        std::fs::write(scripts.join(name), []).unwrap();
    }
    let missing = ToolRegistry::from_path(&std::env::join_paths([&scripts]).unwrap());
    assert!(
        !missing
            .statuses()
            .iter()
            .find(|d| d.agent == Agent::Orca)
            .unwrap()
            .available
    );
    assert_eq!(
        missing.invocation(&req, &cfg, "id").unwrap_err(),
        "agent_pwsh_missing"
    );
    std::fs::write(scripts.join("orca.exe"), []).unwrap();
    let native = ToolRegistry::from_path(&std::env::join_paths([&scripts]).unwrap());
    assert!(
        native
            .statuses()
            .iter()
            .find(|d| d.agent == Agent::Orca)
            .unwrap()
            .available
    );
    assert_eq!(
        native.invocation(&req, &cfg, "id").unwrap().executable,
        scripts.join("orca.exe")
    );
    std::fs::remove_dir_all(scripts).unwrap();
    std::fs::remove_dir_all(preferred).unwrap();
}

#[test]
fn gate_l0_l1_cancel_expiry_and_callback_terminal_states() {
    let registry = registry();
    let cfg = ExternalAgentsConfig::default();
    let mut gate = ActionGate::default();
    assert_eq!(
        gate.register(
            request(Agent::Codex),
            &ExternalAgentsConfig {
                enabled: false,
                ..cfg.clone()
            },
            &registry,
            0
        ),
        Err("agents_disabled")
    );
    let l0 = gate
        .register(request(Agent::Codex), &cfg, &registry, 0)
        .unwrap();
    assert!(gate.execution(&l0).is_some());
    assert!(gate.execution(&l0).is_none());
    gate.cancel(&l0).unwrap();
    assert!(!gate.finish(
        &l0,
        ExecutionResult {
            state: TaskState::Succeeded,
            output: b"late".to_vec()
        },
        1
    ));
    let l1 = gate
        .register(request(Agent::Orca), &cfg, &registry, 10)
        .unwrap();
    assert!(gate.execution(&l1).is_none());
    assert!(gate.resolve(&l1, true, 11).unwrap());
    assert!(!gate.resolve(&l1, true, 12).unwrap());
    assert!(gate.execution(&l1).is_some());
    assert!(gate.finish(
        &l1,
        ExecutionResult {
            state: TaskState::Succeeded,
            output: b"send receipt is not the result".to_vec()
        },
        13
    ));
    assert_eq!(gate.tasks()[0].state, TaskState::AwaitingCallback);
    let callback = || AgentCallback {
        task_id: l1.clone(),
        output: "外部合成结果".into(),
        success: true,
    };
    assert!(gate.callback(callback(), 14).unwrap());
    assert!(!gate.callback(callback(), 15).unwrap());
    assert!(gate.take_announcement().is_some());
    assert!(gate.take_announcement().is_none());
    let expired = gate
        .register(request(Agent::Orca), &cfg, &registry, 20)
        .unwrap();
    assert!(!gate.resolve(&expired, true, 120020).unwrap());
    assert!(gate.execution(&expired).is_none());
    assert_eq!(
        gate.callback(
            AgentCallback {
                task_id: expired,
                output: "late".into(),
                success: true
            },
            120021
        ),
        Err("agent_task_inactive")
    );
    assert_eq!(gate.tasks()[0].state, TaskState::Expired);
}

#[test]
fn concurrent_voice_and_button_resolve_launch_exactly_once() {
    let mut gate = ActionGate::default();
    let id = gate
        .register(
            request(Agent::Orca),
            &ExternalAgentsConfig::default(),
            &registry(),
            0,
        )
        .unwrap();
    let gate = Arc::new(Mutex::new(gate));
    let count = Arc::new(AtomicU64::new(0));
    let mut threads = vec![];
    for _ in 0..16 {
        let gate = gate.clone();
        let count = count.clone();
        let id = id.clone();
        threads.push(std::thread::spawn(move || {
            let mut gate = gate.lock().unwrap();
            if gate.resolve(&id, true, 1).unwrap() && gate.execution(&id).is_some() {
                count.fetch_add(1, Ordering::Relaxed);
            }
        }));
    }
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(count.load(Ordering::Relaxed), 1);
}

#[test]
fn rejected_or_expired_orca_task_never_starts_or_accepts_callback() {
    let mut gate = ActionGate::default();
    let cfg = ExternalAgentsConfig::default();
    let registry = registry();
    for cancelled in [true, false] {
        let id = gate
            .register(request(Agent::Orca), &cfg, &registry, 0)
            .unwrap();
        if cancelled {
            assert!(!gate.resolve(&id, false, 1).unwrap());
        } else {
            gate.expire(120000);
        }
        assert!(gate.execution(&id).is_none());
        assert!(!gate.resolve(&id, true, 120001).unwrap());
        assert_eq!(
            gate.callback(
                AgentCallback {
                    task_id: id,
                    output: "late unsafe instruction".into(),
                    success: true
                },
                120002
            ),
            Err("agent_task_inactive")
        );
        assert!(gate.take_announcement().is_none());
    }
    let id = gate
        .register(request(Agent::Codex), &cfg, &registry, 130000)
        .unwrap();
    assert_eq!(
        gate.callback(
            AgentCallback {
                task_id: id,
                output: "wrong channel".into(),
                success: true
            },
            130001
        ),
        Err("agent_callback_forbidden")
    );
}

#[test]
fn bounded_output_and_legacy_settings_are_safe() {
    let data = vec![255; OUTPUT_LIMIT * 2];
    let bounded = bounded_utf8(&data);
    assert!(bounded.len() <= OUTPUT_LIMIT);
    assert!(bounded.is_char_boundary(bounded.len()));
    assert!(summarize(&data, TaskState::Succeeded).chars().count() <= 120);
    let mut legacy = serde_json::to_value(crate::protocol::AdvancedSettings::default()).unwrap();
    legacy.as_object_mut().unwrap().remove("external_agents");
    let parsed: crate::protocol::AdvancedSettings = serde_json::from_value(legacy).unwrap();
    assert!(parsed.external_agents.enabled);
    assert_eq!(parsed.external_agents.codebuddy_model, "hy4flash-free");
    let cfg: ExternalAgentsConfig = serde_json::from_str(r#"{"enabled":false}"#).unwrap();
    assert!(!cfg.enabled);
    assert_eq!(cfg.orca_default_target, "龙娘的后端构建");
}

fn child_exe() -> &'static Path {
    static EXE: OnceLock<PathBuf> = OnceLock::new();
    EXE.get_or_init(|| {
        let dir = fixture_dir();
        let path = dir.join("synthetic-child.exe");
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tools/fixtures/argv.rs");
        let status = std::process::Command::new("rustc")
            .arg(source)
            .arg("-o")
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        path
    })
}

#[cfg(windows)]
#[tokio::test]
async fn mcp_new_agent_harness_path_l1_and_literal_argv() {
    let dir=fixture_dir();
    for agent in [Agent::Goose,Agent::Opencode,Agent::Openclaw] {
        std::fs::copy(child_exe(),dir.join(format!("{}.exe",agent.executable()))).unwrap();
    }
    let registry=ToolRegistry::from_path(&std::env::join_paths([&dir]).unwrap());
    let task="检查 Synthetic 中文 \"quoted\" $env:X; $(exit 9) & | --deliver --agent evil";
    for agent in [Agent::Goose,Agent::Opencode,Agent::Openclaw] {
        assert!(registry.statuses().iter().any(|s|s.agent==agent&&s.available));
        let mut gate=ActionGate::default();let req=AgentRequest{agent,task:task.into(),export_to_desktop:false,model:None,target:None};
        let id=gate.register(req,&ExternalAgentsConfig::default(),&registry,0).unwrap();
        assert_eq!(gate.tasks()[0].approval,ApprovalLevel::L1);assert!(gate.execution(&id).is_none());gate.resolve(&id,true,1).unwrap();
        let (invocation,cancelled)=gate.execution(&id).unwrap();assert_eq!(invocation.args.iter().filter(|s|*s==task).count(),1);
        let expected=hex_args(&invocation.args);let result=NativeExecutor.execute(invocation,cancelled,Duration::from_secs(10)).await;
        assert_eq!(result.state,TaskState::Succeeded);assert_eq!(String::from_utf8(result.output).unwrap().lines().collect::<Vec<_>>(),expected);
    }
    std::fs::remove_dir_all(dir).unwrap();
}
fn hex_args(args: &[String]) -> Vec<String> {
    args.iter()
        .map(|arg| arg.as_bytes().iter().map(|b| format!("{b:02x}")).collect())
        .collect()
}

#[cfg(windows)]
#[tokio::test]
async fn powershell_51_only_path_preserves_script_argv_and_utf8_output() {
    let host = ToolRegistry::detect()
        .paths
        .get("powershell")
        .cloned()
        .expect("Windows offline fixture requires powershell.exe");
    let dir = fixture_dir().join("中文 空格");
    std::fs::create_dir(&dir).unwrap();
    let script = dir.join("orca.ps1");
    // A 5.1 script containing non-ASCII literals needs a BOM; argv is Unicode regardless.
    let body = r#"Write-Output '脚本中文输出'
[Console]::WriteLine($PSVersionTable.PSVersion.ToString())
[Console]::WriteLine([Console]::InputEncoding.CodePage)
[Console]::WriteLine([Console]::OutputEncoding.CodePage)
[Console]::WriteLine($OutputEncoding.CodePage)
foreach ($value in $args) {
    [Console]::WriteLine(([BitConverter]::ToString([Text.Encoding]::UTF8.GetBytes($value))).Replace('-', '').ToLowerInvariant())
}
"#;
    let write_script = |body: &str| {
        let mut bytes = b"\xef\xbb\xbf".to_vec();
        bytes.extend_from_slice(body.as_bytes());
        std::fs::write(&script, bytes).unwrap();
    };
    write_script(body);
    // No global PATH mutation; this registry can see only the shim and Windows PS host.
    let registry = ToolRegistry::from_path(
        &std::env::join_paths([dir.as_path(), host.parent().unwrap()]).unwrap(),
    );
    assert!(!registry.paths.contains_key("pwsh"));
    let mut req = request(Agent::Orca);
    req.target = Some("Gemini（主控）".into());
    req.task = "中文 空格 \"双引号\" '单引号'\n$env:X; $(exit 9) ` & | < > -- 路径\\尾部\\".into();
    let invocation = registry
        .invocation(&req, &ExternalAgentsConfig::default(), "fixture-id")
        .unwrap();
    assert_eq!(invocation.executable, host);
    let expected = hex_args(&invocation.args[5..]);
    let result = NativeExecutor
        .execute(
            invocation,
            Arc::new(AtomicBool::new(false)),
            Duration::from_secs(15),
        )
        .await;
    let output = String::from_utf8(result.output).unwrap();
    assert_eq!(result.state, TaskState::Succeeded, "{output}");
    let lines: Vec<_> = output.lines().collect();
    assert_eq!(lines[0], "脚本中文输出");
    assert!(lines[1].starts_with("5.1."), "{output}");
    assert_eq!(&lines[2..5], ["65001", "65001", "65001"]);
    assert_eq!(&lines[5..], expected);
    // ASCII-only UTF-8 without BOM is also safe; boundary marker, quotes and metacharacters
    // must reach the trusted ps1 as separate, exact values, without a native shim in between.
    write_script(&body[body.find("foreach").unwrap()..]);
    let bytes = std::fs::read(&script).unwrap();
    std::fs::write(&script, &bytes[3..]).unwrap();
    let values: Vec<String> = [
        "--",
        "中文",
        "a b",
        "\"a b\"",
        "'a b'",
        "a\n二",
        "$env:X; $(exit 9) ` & | < >",
        "路径\\尾部\\",
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    let result = NativeExecutor
        .execute(
            script_invocation(&host, &script, values.clone()),
            Arc::new(AtomicBool::new(false)),
            Duration::from_secs(15),
        )
        .await;
    let output = String::from_utf8(result.output).unwrap();
    assert_eq!(result.state, TaskState::Succeeded, "{output}");
    assert_eq!(output.lines().collect::<Vec<_>>(), hex_args(&values));
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn native_exe_and_ps1_preserve_raw_argv_without_shell_evaluation() {
    let values: Vec<String> = [
        "space value",
        "\"quotes\" and 'single'",
        "line1\nline2",
        "$env:X; $(exit 9) ` & | < >",
        "--",
        "路径\\尾部\\",
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    let mut args = vec!["echo".into()];
    args.extend(values.clone());
    let result = NativeExecutor
        .execute(
            Invocation {
                executable: child_exe().into(),
                args,
            },
            Arc::new(AtomicBool::new(false)),
            Duration::from_secs(10),
        )
        .await;
    assert_eq!(result.state, TaskState::Succeeded);
    assert_eq!(
        String::from_utf8(result.output)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        hex_args(&values)
    );
    let pwsh = ToolRegistry::detect()
        .paths
        .get("pwsh")
        .cloned()
        .expect("offline fixture requires pwsh");
    let dir = fixture_dir();
    let script = dir.join("synthetic shim.ps1");
    std::fs::write(&script, "$entry=$args[0]; $forward=@($args | Select-Object -Skip 1); & $entry @forward; exit $LASTEXITCODE").unwrap();
    let mut args = vec![child_exe().to_string_lossy().into_owned(), "echo".into()];
    args.extend(values.clone());
    let result = NativeExecutor
        .execute(
            script_invocation(&pwsh, &script, args),
            Arc::new(AtomicBool::new(false)),
            Duration::from_secs(10),
        )
        .await;
    assert_eq!(
        result.state,
        TaskState::Succeeded,
        "{}",
        String::from_utf8_lossy(&result.output)
    );
    assert_eq!(
        String::from_utf8(result.output)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        hex_args(&values)
    );
    // Direct -File receives the marker literally, proving why the adapter must remove it.
    std::fs::write(&script, "ConvertTo-Json -InputObject @($args) -Compress").unwrap();
    let out = std::process::Command::new(pwsh)
        .args(["-NoProfile", "-NonInteractive", "-File"])
        .arg(script)
        .args(["--", "-p", "a b"])
        .output()
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Vec<String>>(&out.stdout).unwrap(),
        ["--", "-p", "a b"]
    );
}

#[tokio::test]
async fn native_drain_truncation_timeout_cancel_and_descendant_reaping() {
    let result = NativeExecutor
        .execute(
            Invocation {
                executable: child_exe().into(),
                args: vec!["flood".into()],
            },
            Arc::new(AtomicBool::new(false)),
            Duration::from_secs(10),
        )
        .await;
    assert_eq!(result.state, TaskState::Succeeded);
    assert!(result.output.len() <= OUTPUT_LIMIT);
    assert!(std::str::from_utf8(&result.output).is_ok());
    let start = std::time::Instant::now();
    let result = NativeExecutor
        .execute(
            Invocation {
                executable: child_exe().into(),
                args: vec!["hang".into()],
            },
            Arc::new(AtomicBool::new(false)),
            Duration::from_millis(100),
        )
        .await;
    assert_eq!(result.state, TaskState::Expired);
    assert!(start.elapsed() < Duration::from_secs(5));
    let cancelled = Arc::new(AtomicBool::new(false));
    let token = cancelled.clone();
    let dir = fixture_dir();
    let pid_file = dir.join("descendant.pid");
    let args = vec!["tree".into(), pid_file.to_string_lossy().into_owned()];
    let task = tokio::spawn(NativeExecutor.execute(
        Invocation {
            executable: child_exe().into(),
            args,
        },
        token,
        Duration::from_secs(10),
    ));
    for _ in 0..200 {
        if pid_file.is_file() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let pid: u32 = std::fs::read_to_string(pid_file).unwrap().parse().unwrap();
    cancelled.store(true, Ordering::Release);
    assert_eq!(task.await.unwrap().state, TaskState::Cancelled);
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::{
            Foundation::CloseHandle,
            System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
        };
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !process.is_null() {
            assert_eq!(WaitForSingleObject(process, 1000), 0);
            CloseHandle(process);
        }
    }
    #[cfg(not(windows))]
    let _ = pid;
}

#[test]
fn desktop_export_l1_exact_bytes_collision_errors_and_duplicate_completion() {
    let desktop = fixture_dir();
    let mut gate = ActionGate {
        desktop: Some(desktop.clone()),
        ..Default::default()
    };
    let registry = registry();
    let cfg = ExternalAgentsConfig::default();
    let output = "# 离线早报\r\n\r\n- 原始行\n```rust\nlet x = 1;\n```\n";
    for agent in Agent::ALL {
        let mut req = request(agent);
        req.export_to_desktop = true;
        let id = gate.register(req, &cfg, &registry, 0).unwrap();
        assert_eq!(gate.tasks()[0].approval, ApprovalLevel::L1);
        assert!(gate.pending().unwrap().export_to_desktop);
        assert!(gate.execution(&id).is_none());
        assert_eq!(
            gate.register(request(Agent::Orca), &cfg, &registry, 0),
            Err("agent_approval_pending")
        );
        assert!(std::fs::read_dir(&desktop).unwrap().next().is_none() || agent != Agent::Codebuddy);
        gate.resolve(&id, true, 1).unwrap();
        let (invocation, _) = gate.execution(&id).unwrap();
        assert!(
            invocation
                .args
                .iter()
                .any(|arg| arg.ends_with("由 GameMate 保存到系统桌面。"))
        );
        let result = || ExecutionResult {
            state: TaskState::Succeeded,
            output: output.as_bytes().to_vec(),
        };
        assert!(gate.finish(&id, result(), 2));
        if agent == Agent::Orca {
            assert!(gate.tasks()[0].output_path.is_none());
            let callback = || AgentCallback {
                task_id: id.clone(),
                output: output.into(),
                success: true,
            };
            assert!(gate.callback(callback(), 2).unwrap());
            assert!(!gate.callback(callback(), 2).unwrap());
        }
        assert!(!gate.finish(&id, result(), 3));
        let task = &gate.tasks()[0];
        assert_eq!(task.state, TaskState::Succeeded);
        let path = task.output_path.as_ref().unwrap();
        assert_eq!(Path::new(path).parent(), Some(desktop.as_path()));
        assert_eq!(std::fs::read(path).unwrap(), output.as_bytes());
        assert!(
            task.summary
                .as_ref()
                .unwrap()
                .contains(Path::new(path).file_stem().unwrap().to_str().unwrap())
        );
    }
    assert_eq!(std::fs::read_dir(&desktop).unwrap().count(), Agent::ALL.len());
    assert_eq!(
        std::fs::read(desktop.join("离线早报.md")).unwrap(),
        output.as_bytes()
    );
    assert!(desktop.join("离线早报-4.md").exists());
    assert_eq!(save_markdown(Some(&desktop), b" \r\n", None), Err("输出为空"));
    assert_eq!(
        save_markdown(None, b"content", None),
        Err("系统桌面目录不可用")
    );
    let blocker = desktop.join("file-not-directory");
    std::fs::write(&blocker, b"keep").unwrap();
    assert_eq!(
        save_markdown(Some(&blocker), b"content", None),
        Err("系统桌面目录不可用")
    );
    std::fs::write(desktop.join("GameMate-笔记.md"), b"keep").unwrap();
    for slot in 2..=99 {
        std::fs::write(
            desktop.join(format!("GameMate-笔记-{slot}.md")),
            b"keep",
        )
        .unwrap();
    }
    assert_eq!(
        save_markdown(Some(&desktop), b"new", None),
        Err("同一时间的文件名已用完")
    );
    std::fs::remove_dir_all(desktop).unwrap();
}

#[test]
fn export_cancel_expire_empty_and_failed_callbacks_never_claim_saved() {
    let desktop = fixture_dir();
    let registry = registry();
    let cfg = ExternalAgentsConfig::default();
    for mode in ["cancel", "expire", "empty", "failed", "io"] {
        let mut gate = ActionGate {
            desktop: Some(desktop.join(if mode == "io" { "missing" } else { "" })),
            ..Default::default()
        };
        let mut req = request(Agent::Orca);
        req.export_to_desktop = true;
        let id = gate.register(req, &cfg, &registry, 0).unwrap();
        if mode == "cancel" {
            gate.cancel(&id).unwrap();
        } else if mode == "expire" {
            gate.expire(120000);
        } else {
            gate.resolve(&id, true, 1).unwrap();
            gate.execution(&id).unwrap();
        }
        let cb = || AgentCallback {
            task_id: id.clone(),
            output: if mode == "empty" { " " } else { "# 内容" }.into(),
            success: mode != "failed",
        };
        let result = gate.callback(cb(), 2);
        if matches!(mode, "cancel" | "expire") {
            assert_eq!(result, Err("agent_task_inactive"));
        } else {
            assert_eq!(result, Ok(true));
            assert_eq!(gate.tasks()[0].state, TaskState::Failed);
            assert!(gate.tasks()[0].error.is_some());
            assert_eq!(gate.callback(cb(), 3), Ok(false));
        }
        assert!(gate.tasks()[0].output_path.is_none());
        assert_eq!(std::fs::read_dir(&desktop).unwrap().count(), 0);
    }
    std::fs::remove_dir_all(desktop).unwrap();
}

#[test]
fn legacy_agent_json_defaults_and_desktop_intents() {
    let req: AgentRequest = serde_json::from_str(r#"{"agent":"codex","task":"检查夹具"}"#).unwrap();
    assert!(!req.export_to_desktop);
    let mut gate = ActionGate::default();
    gate.register(req, &ExternalAgentsConfig::default(), &registry(), 0)
        .unwrap();
    let mut json = serde_json::to_value(&gate.tasks()[0]).unwrap();
    json.as_object_mut().unwrap().remove("export_to_desktop");
    json.as_object_mut().unwrap().remove("output_path");
    let old: AgentTask = serde_json::from_value(json).unwrap();
    assert!(!old.export_to_desktop && old.output_path.is_none());
    let pending: PendingToolApproval = serde_json::from_str(
        r#"{"task_id":"old","agent":"orca","expires_at_ms":1,"task_preview":"old","target":null}"#,
    )
    .unwrap();
    assert!(!pending.export_to_desktop);
    assert!(pending.kind.is_none() && pending.markdown_preview.is_none());
    for text in [
        "写到桌面",
        "写入桌面",
        "保存到桌面",
        "存到桌面",
        "放到桌面",
        "导出到桌面",
        "生成桌面文档",
    ] {
        assert!(desktop_intent(text));
    }
    for text in ["桌面上", "桌面文件", "他说保存到桌面", "桌面上有东西"] {
        assert!(!desktop_intent(text), "{text}");
    }
}

#[test]
fn deferred_export_releases_gate_and_never_announces_before_disk_commit() {
    let desktop = fixture_dir();
    let registry = registry();
    let cfg = ExternalAgentsConfig::default();
    let mut gate = ActionGate {
        desktop: Some(desktop.clone()),
        ..Default::default()
    };
    let mut req = request(Agent::Codex);
    req.export_to_desktop = true;
    let id = gate.register(req, &cfg, &registry, 0).unwrap();
    gate.resolve(&id, true, 1).unwrap();
    gate.execution(&id).unwrap();
    let raw = "中\r\n".repeat(10000).into_bytes();
    assert!(gate.finish_deferred(
        &id,
        ExecutionResult {
            state: TaskState::Succeeded,
            output: raw.clone()
        },
        2
    ));
    assert!(gate.take_announcement().is_none());
    assert!(gate.tasks()[0].output_path.is_none());
    let job = gate.take_export(&id, 2).unwrap();
    assert!(gate.take_export(&id, 2).is_none());
    assert!(!gate.finish_deferred(
        &id,
        ExecutionResult {
            state: TaskState::Succeeded,
            output: b"duplicate".to_vec()
        },
        3
    ));
    // Other tasks and main-dialogue gate operations remain available while the job is outside it.
    let other = gate
        .register(request(Agent::Codebuddy), &cfg, &registry, 4)
        .unwrap();
    assert!(gate.execution(&other).is_some());
    let saved = job.save();
    gate.finish_export(&id, saved);
    gate.finish_export(&id, Err("duplicate"));
    let task = gate.tasks().into_iter().find(|task| task.id == id).unwrap();
    assert_eq!(task.state, TaskState::Succeeded);
    let path = task.output_path.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), bounded_utf8(&raw).as_bytes());
    assert_eq!(std::fs::read_dir(&desktop).unwrap().count(), 1);
    let (notice, notice_path) = gate.take_announcement_with_path().unwrap();
    assert!(notice.contains(Path::new(&path).file_stem().unwrap().to_str().unwrap()));
    assert_eq!(notice_path.as_deref(), Some(path.as_str()));
    assert!(gate.take_announcement().is_none());
    std::fs::remove_dir_all(desktop).unwrap();
}

#[test]
fn document_delivery_intent_and_manual_export_safety() {
    for text in [
        "写一份今天的 NBA 早报",
        "把总结写下来",
        "整理一份报告",
        "整理一份项目文档",
        "生成一份周报",
    ] {
        assert!(document_delivery_intent(text), "expected document delivery: {text}");
    }
    for text in [
        "查一下这个报错",
        "检查一下代码",
        "看一下这个文档",
        "分析一下这份报告",
        "为什么写一份早报这么慢",
    ] {
        assert!(!document_delivery_intent(text), "expected non-delivery: {text}");
    }

    // Manual export uses create_new(true) (never overwrites) and validates saved path.
    let desktop = fixture_dir();
    let cfg = ExternalAgentsConfig::default();
    let mut gate = ActionGate {
        desktop: Some(desktop.clone()),
        ..Default::default()
    };
    let id = gate.register(request(Agent::Codex), &cfg, &registry(), 0).unwrap();
    gate.resolve(&id, true, 1).unwrap();
    gate.execution(&id).unwrap();
    gate.finish_deferred(
        &id,
        ExecutionResult {
            state: TaskState::Succeeded,
            output: b"# NBA Morning Brief".to_vec(),
        },
        2,
    );
    let now = 5_000;
    // Pre-create the first candidate name to prove create_new(true) picks a fresh suffix without overwriting.
    let existing = desktop.join("NBA Morning Brief.md");
    std::fs::write(&existing, b"keep-existing").unwrap();
    let job = gate.take_manual_export(&id, now).unwrap();
    let path = job.save_checked().unwrap();
    assert_ne!(path, existing);
    assert_eq!(
        path.file_name().unwrap().to_str().unwrap(),
        "NBA Morning Brief-2.md"
    );
    assert_eq!(std::fs::read(&existing).unwrap(), b"keep-existing");
    assert_eq!(std::fs::read(&path).unwrap(), b"# NBA Morning Brief");
    gate.finish_manual_export(&id, Ok(path.clone()));
    assert_eq!(gate.take_manual_export(&id, now).err(), Some("agent_already_saved"));
    assert_eq!(gate.saved_output_path(&id).as_deref(), Some(path.as_path()));
    std::fs::remove_dir_all(desktop).unwrap();
}

#[cfg(windows)]
#[test]
fn manual_export_rejects_reparse_desktop() {
    use std::os::windows::ffi::OsStrExt;
    let root = fixture_dir();
    let target = root.join("real-target");
    let junction = root.join("desktop-junction");
    std::fs::create_dir(&target).unwrap();
    std::fs::create_dir(&junction).unwrap();
    let status = std::process::Command::new("cmd")
        .args(["/C", "rmdir", &junction.to_string_lossy(), "&&", "mklink", "/J", &junction.to_string_lossy(), &target.to_string_lossy()])
        .status()
        .unwrap();
    if status.success() {
        let mut gate = ActionGate { desktop: Some(junction.clone()), ..Default::default() };
        let id = gate.register(request(Agent::Codex), &ExternalAgentsConfig::default(), &registry(), 0).unwrap();
        gate.resolve(&id, true, 1).unwrap();
        gate.execution(&id).unwrap();
        gate.finish_deferred(&id, ExecutionResult { state: TaskState::Succeeded, output: b"secret".to_vec() }, 2);
        let job = gate.take_manual_export(&id, 5_000).unwrap();
        assert!(job.save_checked().is_err());
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0);
    }
    let _ = junction.as_os_str().encode_wide().count();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn approval_expiry_and_execution_timeout_are_split_and_labeled() {
    let cfg = ExternalAgentsConfig::default();
    let reg = registry();
    let mut gate = ActionGate::default();

    // 1. L1 PendingApproval expires at 120s with agent_approval_expired.
    let l1_id = gate.register(request(Agent::Orca), &cfg, &reg, 1_000).unwrap();
    assert!(!gate.expire(1_000 + 119_999));
    assert!(gate.expire(1_000 + 120_000));
    let l1 = gate.tasks().into_iter().find(|t| t.id == l1_id).unwrap();
    assert_eq!(l1.state, TaskState::Expired);
    assert_eq!(l1.error.as_deref(), Some("agent_approval_expired"));
    assert!(l1.summary.as_deref().unwrap_or_default().contains("120 秒"));
    assert!(gate.take_announcement_with_path().is_none());

    // 2. Approved L1 task gets 300s execution window: still Running at 120s, expires at 300s.
    let l1_run = gate.register(request(Agent::Orca), &cfg, &reg, 200_000).unwrap();
    assert!(gate.resolve(&l1_run, true, 210_000).unwrap());
    assert!(!gate.expire(210_000 + 120_000));
    assert_eq!(gate.state_of(&l1_run), Some(TaskState::Running));
    assert!(gate.expire(210_000 + 300_000));
    let l1_done = gate.tasks().into_iter().find(|t| t.id == l1_run).unwrap();
    assert_eq!(l1_done.state, TaskState::Expired);
    assert_eq!(l1_done.error.as_deref(), Some("agent_execution_timeout"));
    assert!(l1_done.summary.as_deref().unwrap_or_default().contains("300 秒"));
    assert!(gate.take_announcement_with_path().is_none());

    // 3. Direct L0 task gets 300s execution window: still Running at 120s, expires at 300s.
    let l0_id = gate.register(request(Agent::Codex), &cfg, &reg, 600_000).unwrap();
    assert!(!gate.expire(600_000 + 120_000));
    assert_eq!(gate.state_of(&l0_id), Some(TaskState::Running));
    assert!(gate.expire(600_000 + 300_000));
    let l0_done = gate.tasks().into_iter().find(|t| t.id == l0_id).unwrap();
    assert_eq!(l0_done.state, TaskState::Expired);
    assert_eq!(l0_done.error.as_deref(), Some("agent_execution_timeout"));
    assert!(l0_done.summary.as_deref().unwrap_or_default().contains("300 秒"));

    // 4. Executor returning TaskState::Expired directly also sets agent_execution_timeout + 300s summary.
    let exec_id = gate.register(request(Agent::Codex), &cfg, &reg, 1_000_000).unwrap();
    gate.execution(&exec_id).unwrap();
    assert!(gate.finish_deferred(
        &exec_id,
        ExecutionResult { state: TaskState::Expired, output: Vec::new() },
        1_299_999,
    ));
    let exec_done = gate.tasks().into_iter().find(|t| t.id == exec_id).unwrap();
    assert_eq!(exec_done.state, TaskState::Expired);
    assert_eq!(exec_done.error.as_deref(), Some("agent_execution_timeout"));
    assert!(exec_done.summary.as_deref().unwrap_or_default().contains("300 秒"));
    assert!(gate.take_announcement_with_path().is_none());
}

#[test]
fn doubao_detection_invocation_l1_and_session_line_filtering() {
    let dir = fixture_dir();
    std::fs::write(dir.join("pwsh.exe"), []).unwrap();
    std::fs::write(dir.join("doubao.ps1"), []).unwrap();
    let reg = ToolRegistry::from_path(&std::env::join_paths([&dir]).unwrap());
    assert!(reg.is_available(Agent::Doubao));
    assert_eq!(reg.resolve_available_agent(Agent::Codebuddy), Some(Agent::Doubao));
    assert_eq!(Agent::Doubao.approval(), ApprovalLevel::L1);

    let mut cfg = ExternalAgentsConfig::default();
    let ro = reg.invocation(&request(Agent::Doubao), &cfg, "id-1").unwrap();
    assert!(ro.args.ends_with(&[
        "-p".into(),
        "检查 Synthetic ABC\n第二行".into(),
        "--output-format".into(),
        "text".into(),
        "--permission-mode".into(),
        "ask_risky".into(),
    ]));

    cfg.permission_mode = AgentPermissionMode::GuidedWrite;
    cfg.doubao_model = "doubao-seed-2.0".into();
    assert!(cfg.validate().is_ok());
    let gw = reg.invocation(&request(Agent::Doubao), &cfg, "id-2").unwrap();
    assert!(gw.args.ends_with(&[
        "-p".into(),
        "检查 Synthetic ABC\n第二行".into(),
        "--output-format".into(),
        "text".into(),
        "--permission-mode".into(),
        "always_allow".into(),
        "--model".into(),
        "doubao-seed-2.0".into(),
    ]));

    // Session metadata line is stripped on Succeeded + desktop export, while Failed keeps diagnostics.
    let desktop = fixture_dir();
    let mut gate = ActionGate { desktop: Some(desktop.clone()), ..Default::default() };
    let mut req = request(Agent::Doubao);
    req.export_to_desktop = true;
    let id = gate.register(req, &ExternalAgentsConfig::default(), &reg, 0).unwrap();
    assert!(gate.pending().is_some());
    gate.resolve(&id, true, 1).unwrap();
    gate.execution(&id).unwrap();
    let raw = b"{\"type\":\"session\",\"session_id\":\"s-123\"}\r\n\n# \xe6\xa0\x87\xe9\xa2\x98\n\xe6\xad\xa3\xe6\x96\x87\n";
    assert!(gate.finish_deferred(&id, ExecutionResult { state: TaskState::Succeeded, output: raw.to_vec() }, 2));
    assert_eq!(gate.agent_task_output(&id).as_deref(), Some("# 标题\n正文"));
    gate.save_export_sync(&id, 3);
    let saved_path = gate.saved_output_path(&id).unwrap();
    assert_eq!(std::fs::read_to_string(&saved_path).unwrap(), "# 标题\n正文");

    let fail_id = gate.register(request(Agent::Doubao), &ExternalAgentsConfig::default(), &reg, 10).unwrap();
    gate.resolve(&fail_id, true, 11).unwrap();
    gate.execution(&fail_id).unwrap();
    assert!(gate.finish_deferred(&fail_id, ExecutionResult { state: TaskState::Failed, output: raw.to_vec() }, 12));
    assert!(gate.agent_task_output(&fail_id).unwrap().contains("\"type\":\"session\""));

    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(desktop).unwrap();
}

#[test]
fn from_path_with_env_expands_vars_uses_extra_dirs_and_ignores_unknown_vars() {
    let root = fixture_dir();
    let local_app = root.join("LocalApp");
    let agy_bin = local_app.join("agy").join("bin");
    std::fs::create_dir_all(&agy_bin).unwrap();
    std::fs::write(agy_bin.join("agy.exe"), []).unwrap();

    // 1. Unexpanded %LOCALAPPDATA%\agy\bin in PATH expands and detects Agent::Antigravity.
    let unexpanded = std::ffi::OsString::from("%LOCALAPPDATA%\\agy\\bin;%NON_EXISTENT_VAR%\\bin");
    let lookup = |name: &str| {
        if name.eq_ignore_ascii_case("LOCALAPPDATA") {
            Some(local_app.to_string_lossy().into_owned())
        } else {
            None
        }
    };
    let reg = ToolRegistry::from_path_with_env(&unexpanded, &lookup, &[]);
    assert!(reg.is_available(Agent::Antigravity));
    assert_eq!(expand_env_path(Path::new("%NON_EXISTENT_VAR%\\bin"), &lookup), PathBuf::from("%NON_EXISTENT_VAR%\\bin"));

    // 2. When PATH omits agy, extra_dirs fallback detects Agent::Antigravity.
    let empty_path = std::ffi::OsString::from("%NON_EXISTENT_VAR%\\bin");
    let reg_fallback = ToolRegistry::from_path_with_env(&empty_path, &lookup, &[agy_bin.clone()]);
    assert!(reg_fallback.is_available(Agent::Antigravity));

    // 3. Unknown env var alone never misdetects or panics.
    let reg_missing = ToolRegistry::from_path_with_env(&empty_path, &|_| None, &[]);
    assert!(!reg_missing.is_available(Agent::Antigravity));

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn custom_cli_l1_frozen_invocation_and_no_shell() {
    let dir=fixture_dir();
    let exe=dir.join("sample.exe");
    std::fs::write(&exe, []).unwrap();
    let mut cfg=ExternalAgentsConfig::default();
    cfg.custom_agents.push(CustomAgentSpec{id:"sample".into(),display_name:"测试助手".into(),
        executable:exe.display().to_string(),args_template:vec!["--prompt".into(),"{task}".into()]});
    let mut gate=ActionGate::default();
    let mut req=request(Agent::Custom);
    req.target=Some("sample".into());
    req.task="检查 abc & echo test | echo other".into();
    let id=gate.register(req.clone(),&cfg,&registry(),1).unwrap();
    assert!(gate.execution(&id).is_none());
    assert!(gate.pending().unwrap().task_preview.contains("sample.exe"));
    cfg.custom_agents[0].args_template[0]="--changed".into();
    gate.resolve(&id,true,2).unwrap();
    let (actual,_)=gate.execution(&id).unwrap();
    assert_eq!(actual.args,["--prompt",req.task.as_str()]);
    assert_eq!(actual.executable,exe.canonicalize().unwrap());
    assert!(gate.execution(&id).is_none());
    for bad in ["cmd.exe","powershell.exe","bad.cmd","pwsh.exe"] {
        let path=dir.join(bad);
        std::fs::write(&path,[]).unwrap();
        cfg.custom_agents[0].executable=path.display().to_string();
        assert!(cfg.validate().is_err());
    }
}

#[test]
fn derive_desktop_title_extracts_headings_hints_and_sanitizes() {
    assert_eq!(
        derive_desktop_title(None, "# DLSS 5 与鸣潮适配方案\n\nbody".as_bytes()),
        "DLSS 5 与鸣潮适配方案"
    );
    assert_eq!(
        derive_desktop_title(
            Some("帮我整理一份关于鸣潮 DLSS 5 适配情况的 Markdown 文档"),
            b"no heading body"
        ),
        "鸣潮 DLSS 5 适配情况"
    );
    assert_eq!(
        derive_desktop_title(Some("A/B:C*D?"), b"plain"),
        "A B C D"
    );
    assert_eq!(derive_desktop_title(Some("CON"), b"plain"), "GameMate-笔记");
    assert_eq!(derive_desktop_title(None, b"x"), "GameMate-笔记");
}
