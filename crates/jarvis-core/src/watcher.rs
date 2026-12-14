use crate::protocol::GameAttachStatus;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[path = "steam_games.rs"]
mod steam_games;
#[path = "launcher_games.rs"]
mod launcher_games;
#[path = "universal.rs"]
pub(crate) mod universal;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessWatchSnapshot {
    pub game_status: GameAttachStatus,
    pub attached_pid: Option<u32>,
    pub coop_voice_active: bool,
    pub confirmed_launch: Option<String>,
}

const PVP_BLOCKLIST: &[&str] = &[
    "r5apex.exe",
    "cs2.exe",
    "valorant-win64-shipping.exe",
    "tslgame.exe",
    "overwatch.exe",
    "league of legends.exe",
    "cod.exe",
    "bf6.exe",
];

const COMPETITIVE_STEAM_APPS: &[u32] = &[730, 1172470, 1568590, 1938090, 2807960, 4809930];

const SUPPORTED_GAMES: &[(&str, &str, &str, &str)] = &[
    (
        "eldenring.exe",
        "elden_ring",
        "《艾尔登法环》",
        "T0 · ER-Save-Lib 只读",
    ),
    (
        "pbz.exe",
        "phantom_blade_zero",
        "《影之刃零》",
        "主存档时间与前台画面",
    ),
    (
        "phantombladezero.exe",
        "phantom_blade_zero",
        "《影之刃零》",
        "T0 · UE5 SaveGames 监控",
    ),
    (
        "pb0-win64-shipping.exe",
        "phantom_blade_zero",
        "《影之刃零》",
        "T0 · UE5 SaveGames 监控",
    ),
    (
        "sgame-win64-shipping.exe",
        "phantom_blade_zero",
        "《影之刃零》",
        "T0 · UE5 SaveGames 监控",
    ),
    (
        "nightreign.exe",
        "elden_ring_nightreign",
        "《艾尔登法环：黑夜君临》",
        "T1 · 视觉与地图模式",
    ),
    (
        "b1-win64-shipping.exe",
        "black_myth_wukong",
        "《黑神话：悟空》",
        "T0 · UE5 SaveGames 监控",
    ),
    ("gow.exe", "god_of_war", "《战神》", "T1 · 视觉与地图模式"),
    (
        "gowr.exe",
        "god_of_war_ragnarok",
        "《战神：诸神黄昏》",
        "T1 · 视觉与地图模式",
    ),
];

const COOP_VOICE_APPS: &[&str] = &["discord.exe", "kook.exe", "yy.exe", "ts3client_win64.exe"];

fn is_wuthering_waves_client(path: &std::path::Path) -> bool {
    path.components().rev()
        .zip(["Client-Win64-Shipping.exe", "Win64", "Binaries", "Client", "Wuthering Waves Game"])
        .take_while(|(actual, expected)| actual.as_os_str().to_string_lossy().eq_ignore_ascii_case(expected))
        .count() == 5
}

pub fn classify_processes(procs: &[(u32, String)], pvp_auto_sleep: bool) -> ProcessWatchSnapshot {
    let mut coop_voice_active = false;
    let mut pvp_hit: Option<String> = None;
    let mut game_hit: Option<(u32, GameAttachStatus)> = None;

    for (pid, raw_name) in procs {
        let lower = raw_name.to_ascii_lowercase();
        if COOP_VOICE_APPS.contains(&lower.as_str()) {
            coop_voice_active = true;
        }
        if pvp_auto_sleep && pvp_hit.is_none() && PVP_BLOCKLIST.contains(&lower.as_str()) {
            pvp_hit = Some(raw_name.clone());
        }
        if game_hit.is_none() {
            if let Some((_, game_id, display_name, save_tier)) =
                SUPPORTED_GAMES.iter().find(|(exe, _, _, _)| *exe == lower)
            {
                game_hit = Some((
                    *pid,
                    GameAttachStatus::Attached {
                        game_id: (*game_id).to_string(),
                        display_name: (*display_name).to_string(),
                        save_tier: (*save_tier).to_string(),
                    },
                ));
            }
        }
    }

    if let Some(process_name) = pvp_hit {
        return ProcessWatchSnapshot {
            game_status: GameAttachStatus::PausedForPvp { process_name },
            attached_pid: None,
            coop_voice_active,
            confirmed_launch: None,
        };
    }

    if let Some((pid, game_status)) = game_hit {
        return ProcessWatchSnapshot {
            game_status,
            attached_pid: Some(pid),
            coop_voice_active,
            confirmed_launch: None,
        };
    }

    ProcessWatchSnapshot {
        game_status: GameAttachStatus::NoGame,
        attached_pid: None,
        coop_voice_active,
        confirmed_launch: None,
    }
}

#[cfg(windows)]
pub fn enumerate_processes() -> Vec<(u32, String)> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    let mut result = Vec::new();
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
        return result;
    }

    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..unsafe { std::mem::zeroed() }
    };

    let mut has_next = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    while has_next {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
        result.push((entry.th32ProcessID, name));
        has_next = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }

    unsafe {
        CloseHandle(snapshot);
    }
    result
}

#[cfg(not(windows))]
pub fn enumerate_processes() -> Vec<(u32, String)> {
    Vec::new()
}

#[derive(Clone, Copy)]
struct VisibleWindow {
    hwnd: usize,
    pid: u32,
    foreground: bool,
    is_mc_gl_window: bool,
    excluded_shell: bool,
}

// Owned dialogs and the task switcher can be absent from the game-window enumeration.
// These transitions preserve approval identity only, never a frame capture lease.
#[cfg(any(windows, test))]
fn control_transition(pid: u32, shell_pid: u32, class: &str) -> bool {
    pid == std::process::id()
        || pid == 0
        || (pid == shell_pid && matches!(class,
            "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "MultitaskingViewFrame"
            | "TaskSwitcherWnd" | "XamlExplorerHostIslandWindow" | "Progman" | "WorkerW"))
}

#[cfg(windows)]
fn in_control_transition() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetShellWindow, GetWindowThreadProcessId,
    };
    let mut class = [0u16; 96];
    let (mut pid, mut shell) = (0, 0);
    let len = unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return true;
        }
        GetWindowThreadProcessId(hwnd, &mut pid);
        GetWindowThreadProcessId(GetShellWindow(), &mut shell);
        GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32)
    };
    control_transition(pid, shell, &String::from_utf16_lossy(&class[..len.max(0) as usize]))
}

#[cfg(not(windows))]
fn in_control_transition() -> bool {
    false
}

#[cfg(windows)]
fn visible_windows() -> Vec<VisibleWindow> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GWL_EXSTYLE, GetClassNameW, GetClientRect, GetForegroundWindow,
        GetWindow, GetWindowLongW, GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic,
        IsWindowVisible, WS_EX_TOOLWINDOW,
    };
    use windows_sys::core::BOOL;
    struct Collection {
        foreground: HWND,
        windows: Vec<VisibleWindow>,
    }
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
        let collection = unsafe { &mut *(data as *mut Collection) };
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let visible = unsafe {
            IsWindowVisible(hwnd) != 0
                && GetWindow(hwnd, GW_OWNER).is_null()
                && GetWindowTextLengthW(hwnd) > 0
                && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW == 0
                && GetClientRect(hwnd, &mut rect) != 0
        };
        if visible
            && (rect.right - rect.left >= 480 && rect.bottom - rect.top >= 270
                || unsafe { IsIconic(hwnd) != 0 })
        {
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
            if pid != 0 {
                let mut class_buf = [0u16; 64];
                let class_len = unsafe {
                    GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32)
                };
                let class_name = String::from_utf16_lossy(&class_buf[..class_len.max(0) as usize]);
                let is_mc_gl_window = matches!(class_name.as_str(), "GLFW30" | "LWJGL");
                let excluded_shell = class_name.is_empty() || class_name.starts_with("Chrome_WidgetWin")
                    || matches!(class_name.as_str(), "MozillaWindowClass" | "CabinetWClass" | "Progman"
                        | "WorkerW" | "Shell_TrayWnd" | "ConsoleWindowClass" | "ApplicationFrameWindow"
                        | "CASCADIA_HOSTING_WINDOW_CLASS" | "#32770" | "WeChatMainWndForPC");
                collection.windows.push(VisibleWindow {
                    hwnd: hwnd as usize,
                    pid,
                    foreground: hwnd == collection.foreground,
                    is_mc_gl_window,
                    excluded_shell,
                });
            }
        }
        1
    }
    let mut collection = Collection {
        foreground: unsafe { GetForegroundWindow() },
        windows: Vec::new(),
    };
    unsafe { EnumWindows(Some(collect), &mut collection as *mut Collection as LPARAM) };
    collection.windows
}

#[cfg(not(windows))]
fn visible_windows() -> Vec<VisibleWindow> {
    Vec::new()
}

#[cfg(windows)]
fn executable_path(pid: u32) -> Option<PathBuf> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut buffer = vec![0u16; 32_768];
    let mut length = buffer.len() as u32;
    let succeeded =
        unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut length) } != 0;
    unsafe { CloseHandle(handle) };
    succeeded.then(|| PathBuf::from(String::from_utf16_lossy(&buffer[..length as usize])))
}

#[cfg(not(windows))]
fn executable_path(_pid: u32) -> Option<PathBuf> {
    None
}

#[derive(Default)]
struct LaunchTracker {
    initialized: bool,
    /// 当前附着的游戏进程。变 None 代表退出游戏，换成新 pid 代表重新进游戏。
    attached: Option<u32>,
}

impl LaunchTracker {
    /// 进游戏时确认一次。判定依据是「附着到一个新的游戏进程」，不看窗口是否在前台：
    /// 主窗口常常要等加载完才稳定，之前要求连续两次前台扫描，实际一次都不会触发。
    fn confirm_attach(&mut self, pid: Option<u32>) -> bool {
        let first_scan = !self.initialized;
        self.initialized = true;
        let Some(pid) = pid else {
            // 退出游戏，允许下次再进时再喊一次
            self.attached = None;
            return false;
        };
        if self.attached == Some(pid) {
            return false;
        }
        self.attached = Some(pid);
        // 首次扫描时游戏可能早就开着，这不算「刚进游戏」
        !first_scan
    }
}

#[derive(Default)]
pub(crate) struct GameProcessWatcher {
    pub(crate) universal: universal::Session,
    steam_games: Vec<steam_games::InstalledGame>,
    library_refresh: Option<Instant>,
    executable_paths: HashMap<u32, Option<PathBuf>>,
    last_game: Option<u32>,
    launches: LaunchTracker,
}

impl GameProcessWatcher {
    pub(crate) fn scan(&mut self, pvp_auto_sleep: bool) -> Option<ProcessWatchSnapshot> {
        let previous = self.universal.target.take();
        let controls = self.universal.controls.take();
        let processes = enumerate_processes();
        if processes.is_empty() {
            return None;
        }
        let alive: HashSet<_> = processes.iter().map(|(pid, _)| *pid).collect();
        self.executable_paths.retain(|pid, _| alive.contains(pid));
        let by_pid: HashMap<_, _> = processes
            .iter()
            .map(|(pid, name)| (*pid, name.to_ascii_lowercase()))
            .collect();
        let coop_voice_active = by_pid
            .values()
            .any(|name| COOP_VOICE_APPS.contains(&name.as_str()));
        let mut snapshot = ProcessWatchSnapshot {
            game_status: GameAttachStatus::NoGame,
            attached_pid: None,
            coop_voice_active,
            confirmed_launch: None,
        };
        if pvp_auto_sleep
            && let Some((_, name)) = processes
                .iter()
                .find(|(_, name)| PVP_BLOCKLIST.contains(&name.to_ascii_lowercase().as_str()))
        {
            snapshot.game_status = GameAttachStatus::PausedForPvp {
                process_name: name.clone(),
            };
            self.last_game = None;
            self.launches.confirm_attach(None);
            return Some(snapshot);
        }
        if self
            .library_refresh
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(45))
        {
            let roots = ["ProgramFiles(x86)", "ProgramFiles"]
                .into_iter()
                .filter_map(std::env::var_os)
                .map(|root| PathBuf::from(root).join("Steam"));
            let running_steam = by_pid
                .iter()
                .find(|(_, name)| *name == "steam.exe")
                .and_then(|(pid, _)| executable_path(*pid))
                .and_then(|path| path.parent().map(PathBuf::from));
            self.steam_games = steam_games::load_libraries(roots.chain(running_steam));
            self.universal.stores.refresh();
            crate::save::pbz::remember_install(self.steam_games.iter()
                .find(|g|g.appid==4115450).map(|g|PathBuf::from(&g.directory)));
            self.library_refresh = Some(Instant::now());
        }
        let launcher_dirs: Vec<PathBuf> = processes
            .iter()
            .filter(|(_, name)| {
                let lower = name.to_ascii_lowercase();
                lower.starts_with("pcl")
                    || [
                        "plain craft launcher",
                        "hmcl",
                        "bakaxl",
                        "prismlauncher",
                        "modrinth",
                    ]
                    .iter()
                    .any(|kw| lower.contains(kw))
            })
            .filter_map(|(pid, _)| {
                self.executable_paths
                    .entry(*pid)
                    .or_insert_with(|| executable_path(*pid))
                    .as_deref()
                    .and_then(|p| p.parent().map(PathBuf::from))
            })
            .collect();
        crate::minecraft::modpack::remember_launcher_dirs(launcher_dirs);
        let mut windows = visible_windows();
        let in_controls = (previous.is_some() || controls.is_some()) && in_control_transition();
        let mut retained = None;
        windows.sort_by_key(|window| (!window.foreground, Some(window.pid) != self.last_game));
        let mut attached = None;
        let mut generic = None;
        let mut protected = processes.iter().any(|(_, name)| universal::protected(name));
        for window in windows {
            let Some(exe) = by_pid.get(&window.pid) else {
                continue;
            };
            // Java is also used by IDEs and launchers. Attach only with a live mod
            // heartbeat or a confirmed Minecraft OpenGL window class (GLFW30 / LWJGL).
            if matches!(exe.as_str(),"javaw.exe"|"java.exe") {
                if crate::minecraft::read(window.pid).is_some() {
                    attached.get_or_insert((window, GameAttachStatus::Attached {
                        game_id: "minecraft_java".into(),
                        display_name: "《我的世界》".into(),
                        save_tier: "Java 单人世界 · 本地 Mod".into(),
                    }));
                } else if window.is_mc_gl_window {
                    attached.get_or_insert((window, GameAttachStatus::Attached {
                        game_id: "minecraft_java".into(),
                        display_name: "《我的世界》".into(),
                        save_tier: "Java 整合包伴随（无 Mod）".into(),
                    }));
                }
                continue;
            }
            if let Some((_, game_id, display_name, save_tier)) =
                SUPPORTED_GAMES.iter().find(|(name, ..)| *name == exe)
            {
                attached.get_or_insert((
                    window,
                    GameAttachStatus::Attached {
                        game_id: (*game_id).into(),
                        display_name: (*display_name).into(),
                        save_tier: (*save_tier).into(),
                    },
                ));
                continue;
            }
            if [
                "launcher",
                "bootstrap",
                "crashreport",
                "anticheat",
                "protected_game",
                "uninstall",
                "steamwebhelper",
            ]
            .iter()
            .any(|part| exe.contains(part))
            {
                continue;
            }
            // PID reuse invalidates the launcher cache for game identity.
            let Some(ref path) = executable_path(window.pid)
            else {
                continue;
            };
            if is_wuthering_waves_client(path) {
                attached.get_or_insert((
                    window,
                    GameAttachStatus::Attached {
                        game_id: "wuthering_waves".into(),
                        display_name: "《鸣潮》".into(),
                        save_tier: "截图与联网查证".into(),
                    },
                ));
                continue;
            }
            let game = steam_games::identify(&self.steam_games, path);
            if in_controls && let Some(old) = previous.as_ref().or(controls.as_ref())
                && old.pid == window.pid && old.still_open(&window, path)
            {
                retained = Some((window, old.clone()));
            }
            if game.is_some_and(|g| g.appid==4115450) {
                attached.get_or_insert((window, GameAttachStatus::Attached {
                    game_id:"phantom_blade_zero".into(),display_name:"《影之刃零》".into(),
                    save_tier:"主存档时间与前台画面".into(),
                }));
                continue;
            }
            if game.is_some_and(|g| COMPETITIVE_STEAM_APPS.contains(&g.appid)) {
                protected = true;
                if pvp_auto_sleep {
                    snapshot.game_status = GameAttachStatus::PausedForPvp {
                        process_name: exe.clone(),
                    };
                    self.last_game = None;
                    self.launches.confirm_attach(None);
                    return Some(snapshot);
                }
                continue;
            }
            if game.is_some_and(|g| g.appid == 3513350) {
                attached.get_or_insert((window, GameAttachStatus::Attached {
                    game_id: "steam:3513350".into(), display_name: "《鸣潮》".into(),
                    save_tier: "截图与联网查证".into(),
                }));
            } else if window.foreground && !window.excluded_shell && !protected {
                if game.is_none() && universal::allowed_install(path, None) {
                    self.universal.stores.probe(path);
                }
                if let Some(target) = self.universal.identify(&window, path, game) {
                    generic = Some((window, target));
                }
            }
        }
        if !protected && let Some((window, target)) = generic
            && attached.as_ref().is_none_or(|(w, _)| !w.foreground)
        {
            attached = Some((window, target.status.clone()));
            // Keep the same lease only across uninterrupted scans of this exact window.
            self.universal.target = Some(previous.filter(|old| **old == target)
                .unwrap_or_else(|| std::sync::Arc::new(target)));
        }
        if in_controls && !protected && self.universal.target.is_none()
            && attached.as_ref().is_none_or(|(w, _)| !w.foreground)
            && let Some((window, old)) = retained
        {
            attached = Some((window, old.status.clone()));
            self.universal.controls = Some(old);
        }
        let launched = self.launches.confirm_attach(attached.as_ref().map(|(window, _)| window.pid));
        if let Some((window, game_status)) = attached {
            if launched && self.universal.target.is_none() && let GameAttachStatus::Attached { display_name, .. } = &game_status {
                snapshot.confirmed_launch =
                    Some(display_name.trim_matches(['《', '》']).to_string());
            }
            snapshot.game_status = game_status;
            snapshot.attached_pid = Some(window.pid);
        }
        self.last_game = snapshot.attached_pid;
        Some(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_survives_shell_switch_and_owned_dialog_but_not_other_apps() {
        let shell = std::process::id() + 1;
        assert!(control_transition(0, shell, ""));
        assert!(control_transition(shell, shell, "Shell_TrayWnd"));
        assert!(control_transition(shell, shell, "MultitaskingViewFrame"));
        assert!(control_transition(std::process::id(), shell, "#32770"));
        assert!(!control_transition(shell + 1, shell, "Shell_TrayWnd"));
        assert!(!control_transition(shell + 1, shell, "Game"));
        assert!(!control_transition(shell, shell, "CabinetWClass"));
    }

    #[cfg(windows)]
    #[test]
    fn distinguishes_wuthering_waves_from_other_unreal_clients() {
        assert!(is_wuthering_waves_client(std::path::Path::new(
            r"G:\Wuthering Waves\Wuthering Waves Game\Client\Binaries\Win64\Client-Win64-Shipping.exe",
        )));
        assert!(!is_wuthering_waves_client(std::path::Path::new(
            r"G:\Other Game\Client\Binaries\Win64\Client-Win64-Shipping.exe",
        )));
    }

    #[test]
    fn launch_announces_once_per_attach_and_resets_after_exit() {
        let mut tracker = LaunchTracker::default();
        // 首次扫描没有游戏：之后进游戏要喊
        assert!(!tracker.confirm_attach(None));
        assert!(tracker.confirm_attach(Some(7)));
        // 同一进程不重复喊
        assert!(!tracker.confirm_attach(Some(7)));
        assert!(!tracker.confirm_attach(Some(7)));
        // 退出游戏后再进，重新喊
        assert!(!tracker.confirm_attach(None));
        assert!(tracker.confirm_attach(Some(8)));
        assert!(!tracker.confirm_attach(Some(8)));
    }

    #[test]
    fn launch_does_not_announce_for_a_game_that_was_already_running() {
        // GameMate 启动时游戏已经在跑：不算刚进游戏
        let mut warm = LaunchTracker::default();
        assert!(!warm.confirm_attach(Some(9)));
        assert!(!warm.confirm_attach(Some(9)));
        // 但退出后重新进，仍然要喊
        assert!(!warm.confirm_attach(None));
        assert!(warm.confirm_attach(Some(10)));
    }

    #[test]
    fn pvp_takes_priority_over_singleplayer() {
        let procs = vec![
            (100, "eldenring.exe".to_string()),
            (200, "r5apex.exe".to_string()),
            (300, "Discord.exe".to_string()),
        ];
        let snap = classify_processes(&procs, true);
        assert_eq!(
            snap.game_status,
            GameAttachStatus::PausedForPvp {
                process_name: "r5apex.exe".to_string()
            }
        );
        assert_eq!(snap.attached_pid, None);
        assert!(snap.coop_voice_active);
    }

    #[test]
    #[ignore = "requires a running Steam PBZ game with a visible game window"]
    fn live_pbz_window_and_save() {
        let s=GameProcessWatcher::default().scan(true).unwrap();
        assert!(matches!(s.game_status,GameAttachStatus::Attached { ref game_id, .. } if game_id=="phantom_blade_zero"));
        let pid=s.attached_pid.unwrap();
        assert!(visible_windows().iter().any(|w|w.pid==pid));
        assert!(crate::save::active_save_mtime("phantom_blade_zero",&Default::default()).is_some());
    }

    #[test]
    fn detects_elden_ring_and_phantom_blade_zero() {
        let live = classify_processes(&[(22, "PBZ.exe".into())],true);
        assert!(matches!(live.game_status,GameAttachStatus::Attached { ref game_id, .. } if game_id=="phantom_blade_zero"));
        assert_eq!(classify_processes(&[(18,"javaw.exe".into())],true).attached_pid,None);
        let er = classify_processes(&[(42, "EldenRing.exe".to_string())], true);
        assert_eq!(er.attached_pid, Some(42));
        assert!(matches!(
            er.game_status,
            GameAttachStatus::Attached { ref game_id, .. } if game_id == "elden_ring"
        ));

        let pb0 = classify_processes(
            &[
                (77, "PB0-Win64-Shipping.exe".to_string()),
                (88, "KOOK.exe".to_string()),
            ],
            true,
        );
        assert_eq!(pb0.attached_pid, Some(77));
        assert!(pb0.coop_voice_active);
        assert!(matches!(
            pb0.game_status,
            GameAttachStatus::Attached { ref game_id, .. } if game_id == "phantom_blade_zero"
        ));
    }
}
