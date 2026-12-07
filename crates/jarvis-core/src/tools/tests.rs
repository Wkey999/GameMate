use super::*;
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
    for name in ["codebuddy", "agy", "codex", "orca", "pwsh"] {
        std::fs::write(dir.join(format!("{name}.exe")), []).unwrap();
    }
    ToolRegistry::from_path(&std::env::join_paths([&dir]).unwrap())
}
fn request(agent: Agent) -> AgentRequest {
    AgentRequest {
        agent,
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
                    "120s"
                ]
            ),
            Agent::Codex => assert_eq!(
                invocation.args,
                ["exec", "--sandbox", "read-only", "--", task]
            ),
            Agent::Orca => {
                assert_eq!(invocation.args[3], "bot:龙娘的后端构建");
                assert_eq!(invocation.args[7], "GameMate fixture-id");
            }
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
fn hex_args(args: &[String]) -> Vec<String> {
    args.iter()
        .map(|arg| arg.as_bytes().iter().map(|b| format!("{b:02x}")).collect())
        .collect()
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
