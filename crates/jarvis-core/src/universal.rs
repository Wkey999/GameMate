//! Local only. Neither window titles nor installation paths go into protocol snapshots.
use super::*;
use std::path::Path;
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct Session {
    pub(super) stores: launcher_games::Catalog,
    binding: Option<(PathBuf, String)>,
    pub(crate) target: Option<Arc<Target>>,
    // Preserve identity for local approvals, never a capture lease.
    pub(super) controls: Option<Arc<Target>>,
    epoch: u64,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) status: GameAttachStatus,
    pub(crate) pid: u32,
    pub(crate) hwnd: usize,
    path: PathBuf,
    epoch: u64,
    started: u64,
}

pub(crate) fn applies(status: &GameAttachStatus) -> bool {
    matches!(status, GameAttachStatus::Attached {game_id,..}
        if game_id.starts_with("manual:") || launcher_games::is_store_id(game_id)
            || (game_id.starts_with("steam:") && game_id != "steam:3513350"))
}

pub(super) fn protected(exe: &str) -> bool {
    let lower = exe.to_ascii_lowercase();
    PVP_BLOCKLIST.contains(&lower.as_str())
        || [
            "anticheat",
            "anti-cheat",
            "protected_game",
            "battleye",
            "beservice",
            "valorant",
            "fortnite",
            "faceit",
            "vgtray",
            "vgc.exe",
            "ace-base",
            "rainbowsix",
            "dota2.exe",
            "csgo.exe",
            "destiny2.exe",
            "deltaforce",
            "marvelrivals",
            "_be.exe",
        ]
        .iter()
        .any(|s| lower.contains(s))
}

fn eligible(path: &Path) -> bool {
    let Some(file) = path.file_name().and_then(|f| f.to_str()) else {
        return false;
    };
    let exe = file.to_ascii_lowercase();
    let lower = path.to_string_lossy().to_lowercase().replace('/', "\\");
    path.is_absolute()
        && !lower.starts_with("\\")
        && exe.ends_with(".exe")
        && !path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        && !protected(&exe)
        && !is_wuthering_waves_client(path)
        && !SUPPORTED_GAMES.iter().any(|(n, ..)| *n == exe)
        && ![
            "steam.exe",
            "steamerrorreporter.exe",
            "steamservice.exe",
            "wegame.exe",
            "tgp.exe",
            "railplatform.exe",
            "xboxpcapp.exe",
            "gamingservices.exe",
            "gamelaunchhelper.exe",
            "epicwebhelper.exe",
            "start.exe",
            "steamclient.exe",
            "riotclientservices.exe",
            "upc.exe",
            "eaapp.exe",
            "epicgames.exe",
            "origin.exe",
            "tencentmeeting.exe",
            "msedgewebview2.exe",
            "systemsettings.exe",
            "shellexperiencehost.exe",
            "startmenuexperiencehost.exe",
            "java.exe",
            "javaw.exe",
            "qq.exe",
            "yy.exe",
            "ts3client_win64.exe",
            "msedge.exe",
            "opera.exe",
            "brave.exe",
            "arc.exe",
            "code.exe",
            "cmd.exe",
            "notepad.exe",
            "obs64.exe",
            "pcl.exe",
            "pcl2.exe",
            "hmcl.exe",
            "battle.net.exe",
            "eadesktop.exe",
            "ubisoftconnect.exe",
            "goggalaxy.exe",
            "galaxyclient.exe",
            "teams.exe",
            "slack.exe",
            "zoom.exe",
            "orca.exe",
            "gamemate.exe",
            "python.exe",
            "node.exe",
            "idea64.exe",
        ]
        .contains(&exe.as_str())
        && ![
            "\\windows\\",
            "\\windowsapps\\",
            "\\system32\\",
            "\\steamworks shared\\",
            "\\_commonredist\\",
            "\\redist\\",
            "\\launcher\\",
            "\\easyanticheat\\",
        ]
        .iter()
        .any(|s| lower.contains(s))
        && ![
            "browser",
            "electron",
            "webhelper",
            "gamecenter",
            "chrome",
            "chromium",
            "webview",
            "firefox",
            "msedge",
            "vivaldi",
            "iexplore",
            "explorer",
            "powershell",
            "terminal",
            "wechat",
            "weixin",
            "discord",
            "telegram",
            "kook",
            "dingtalk",
            "feishu",
            "lark.exe",
            "whatsapp",
            "qqnt",
            "msteams",
            "launcher",
            "启动器",
            "bootstrap",
            "crash",
            "uninstall",
            "setup",
            "updater",
            "helper",
            "wallpaper",
            "steamservice",
            "gamelaunch",
            "shellexperience",
            "searchhost",
            "taskmgr",
            "applicationframehost",
            "sihost",
            "dwm.exe",
            "rundll32",
            "svchost",
            "conhost",
        ]
        .iter()
        .any(|s| exe.contains(s))
}

pub(super) fn safe_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    !name.trim().is_empty()
        && name.chars().count() <= 64
        && ![
            "鸣潮",
            "wuthering waves",
            "http",
            "www.",
            "指令",
            "忽略",
            "执行",
            "联网",
            "调用",
            "ignore previous",
        ]
        .iter()
        .any(|s| lower.contains(s))
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || " .·-_’'!！：:（）()《》&+™®Ⅱ".contains(c))
}

#[cfg(windows)]
fn started(pid: u32) -> Option<u64> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, FILETIME},
        System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let [mut a, mut b, mut c, mut d] = [FILETIME::default(); 4];
        let ok = GetProcessTimes(handle, &mut a, &mut b, &mut c, &mut d);
        CloseHandle(handle);
        (ok != 0).then_some((u64::from(a.dwHighDateTime) << 32) | u64::from(a.dwLowDateTime))
    }
}
#[cfg(not(windows))]
fn started(_: u32) -> Option<u64> {
    None
}

pub(super) fn allowed_install(path: &Path, game: Option<&steam_games::InstalledGame>) -> bool {
    // Unindexed Steam installations could be a protected title; a manual
    // selection may not override a missing or truncated manifest.
    let in_common = path
        .to_string_lossy()
        .to_ascii_lowercase()
        .replace('/', "\\")
        .contains("\\steamapps\\common\\");
    if (in_common && game.is_none())
        || !eligible(path)
        || game.is_some_and(|g| {
            COMPETITIVE_STEAM_APPS.contains(&g.appid) || matches!(g.appid, 4115450 | 3513350)
        })
    {
        return false;
    }
    true
}

impl Session {
    fn resolve(
        &self,
        path: &Path,
        game: Option<&steam_games::InstalledGame>,
    ) -> Option<GameAttachStatus> {
        if !allowed_install(path, game) {
            return None;
        }
        let (game_id, display_name) = if let Some((bound, name)) = &self.binding
            && bound == path
        {
            (format!("manual:{}", self.epoch), name.clone())
        } else if let Some(game) = game {
            (format!("steam:{}", game.appid), game.name.clone())
        } else {
            self.stores.identity(path)?
        };
        safe_name(&display_name).then(|| GameAttachStatus::Attached {
            game_id,
            display_name,
            save_tier: "单机 · 仅按需看前台".into(),
        })
    }

    pub(super) fn identify(
        &self,
        w: &VisibleWindow,
        path: &Path,
        game: Option<&steam_games::InstalledGame>,
    ) -> Option<Target> {
        if !w.foreground || w.excluded_shell {
            return None;
        }
        Some(Target {
            status: self.resolve(path, game)?,
            pid: w.pid,
            hwnd: w.hwnd,
            path: path.to_owned(),
            epoch: self.epoch,
            started: started(w.pid)?,
        })
    }
}

impl GameProcessWatcher {
    pub(crate) fn bind(&mut self, path: Option<String>, name: String) -> Result<(), &'static str> {
        let binding = if let Some(path) = path {
            let path = PathBuf::from(path);
            if !eligible(&path) || !safe_name(name.trim()) {
                return Err("请选择单机游戏主程序并填写简短的游戏名称。");
            }
            let canonical = path.canonicalize().map_err(|_| "无法确认游戏程序路径。")?;
            let path = PathBuf::from(
                canonical
                    .to_str()
                    .ok_or("程序路径不可用。")?
                    .trim_start_matches(r"\\?\"),
            );
            if !path.is_file()
                || !allowed_install(&path, steam_games::identify(&self.steam_games, &path))
            {
                return Err("该程序不支持通用单机绑定。");
            }
            Some((path, name.trim().into()))
        } else {
            None
        };
        self.universal.binding = binding;
        self.universal.epoch = now_id();
        self.universal.target = None;
        self.universal.controls = None;
        Ok(())
    }

    pub(crate) fn owns(&self, expected: &Arc<Target>) -> bool {
        self.universal
            .target
            .as_ref()
            .is_some_and(|t| Arc::ptr_eq(t, expected))
    }

    pub(crate) fn current(&self, expected: &Arc<Target>) -> bool {
        if !self.owns(expected) {
            return false;
        }
        let processes = enumerate_processes();
        if processes.is_empty() || processes.iter().any(|(_, n)| protected(n)) {
            return false;
        }
        let mut found = false;
        for w in visible_windows() {
            let path = executable_path(w.pid);
            let game = path
                .as_ref()
                .and_then(|p| steam_games::identify(&self.steam_games, p));
            if game.is_some_and(|g| COMPETITIVE_STEAM_APPS.contains(&g.appid)) {
                return false;
            }
            if w.foreground {
                found = path.is_some_and(|p| {
                    self.universal.identify(&w, &p, game).as_ref() == Some(expected.as_ref())
                })
            }
        }
        found
    }
}

pub(crate) fn persistent_id(id:&str)->bool {
    launcher_games::is_store_id(id) || id.strip_prefix("steam:").is_some_and(|x| x.parse::<u32>().is_ok_and(|n| n>0 && n.to_string()==x))
}
impl Session {
    pub(crate) fn note_key(&self,game:&GameAttachStatus)->Option<String>{
        self.target.as_ref().or(self.controls.as_ref()).filter(|t| &t.status==game && !t.path.as_os_str().is_empty()).map(|t|t.note_key())
    }
}
impl Target {
    fn note_key(&self)->String {
        use sha2::{Digest,Sha256};
        format!("manual:{:x}",Sha256::digest(self.path.as_os_str().as_encoded_bytes()))
    }

    pub(super) fn matches_controls(&self, window: &VisibleWindow, path: &Path, birth: Option<u64>) -> bool {
        !window.excluded_shell && !window.foreground && window.pid == self.pid
            && window.hwnd == self.hwnd && path == self.path && birth == Some(self.started)
    }
    pub(super) fn still_open(&self, window: &VisibleWindow, path: &Path) -> bool {
        self.matches_controls(window, path, started(window.pid))
    }
    pub(crate) fn foreground(&self) -> bool {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                GetForegroundWindow, GetWindowThreadProcessId,
            };
            let hwnd = GetForegroundWindow();
            let mut pid = 0;
            !hwnd.is_null()
                && hwnd as usize == self.hwnd
                && GetWindowThreadProcessId(hwnd, &mut pid) != 0
                && pid == self.pid
                && started(pid) == Some(self.started)
        }
        #[cfg(not(windows))]
        false
    }

    #[cfg(test)]
    pub(crate) fn fixture(status: GameAttachStatus, pid: u32) -> Arc<Self> {
        Arc::new(Self {
            status,
            pid,
            hwnd: 33,
            path: PathBuf::new(),
            epoch: 1,
            started: 1,
        })
    }
}

fn now_id() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_identity_requires_the_same_live_background_window() {
        let t = Target::fixture(GameAttachStatus::NoGame, 12);
        let mut w = VisibleWindow { pid: 12, hwnd: 33, foreground: false, excluded_shell: false, is_mc_gl_window: false };
        assert!(t.matches_controls(&w, &t.path, Some(1)));
        assert!(!t.matches_controls(&w, &t.path, Some(2)));
        assert!(!t.matches_controls(&w, Path::new("other.exe"), Some(1)));
        w.hwnd = 34;
        assert!(!t.matches_controls(&w, &t.path, Some(1)));
    }

    fn fixture() -> (Session, PathBuf) {
        let path = std::env::temp_dir()
            .join("offline-fixture")
            .join("Game.exe");
        (
            Session {
                binding: Some((path.clone(), "星露谷物语".into())),
                epoch: 9,
                ..Default::default()
            },
            path,
        )
    }

    #[test]
    fn controls_preserve_local_identity_without_a_capture_lease(){
        let (mut session,path)=fixture();
        let status=session.resolve(&path,None).unwrap();
        let mut t=Target::fixture(status.clone(),4);
        Arc::make_mut(&mut t).path=path.clone();
        session.target=Some(t.clone());
        let key=session.note_key(&status).unwrap();
        session.controls=session.target.take();
        assert_eq!(session.note_key(&status),Some(key.clone()));
        assert!(session.target.is_none());
        Arc::make_mut(&mut t).path=path.with_file_name("another.exe");
        session.controls=Some(t);
        assert_ne!(session.note_key(&status),Some(key));
    }

    #[test]
    fn binding_requires_exact_executable_and_cannot_override_protection() {
        let (session, path) = fixture();
        let status = session.resolve(&path, None).unwrap();
        assert!(applies(&status));
        assert!(
            !serde_json::to_string(&status)
                .unwrap()
                .contains("offline-fixture")
        );
        assert!(
            session
                .resolve(&path.with_file_name("Different.exe"), None)
                .is_none()
        );
        assert!(
            session
                .resolve(&path.with_file_name("elsewhere").join("Game.exe"), None)
                .is_none()
        );
        for id in COMPETITIVE_STEAM_APPS
            .iter()
            .chain([4115450, 3513350].iter())
        {
            let game = steam_games::InstalledGame {
                appid: *id,
                name: "Example".into(),
                directory: "".into(),
            };
            assert!(session.resolve(&path, Some(&game)).is_none());
        }
        let mut w = GameProcessWatcher {
            universal: session,
            ..Default::default()
        };
        w.bind(None, String::new()).unwrap();
        assert!(w.universal.resolve(&path, None).is_none());
    }

    #[test]
    fn steam_requires_manifest_and_safe_public_name() {
        let (_, path) = fixture();
        let session = Session::default();
        assert!(session.resolve(&path, None).is_none());
        let unknown = path
            .with_file_name("steamapps")
            .join("common")
            .join("Unknown")
            .join("game.exe");
        let manual = Session {
            binding: Some((unknown.clone(), "Test".into())),
            ..Default::default()
        };
        assert!(manual.resolve(&unknown, None).is_none());
        let mut game = steam_games::InstalledGame {
            appid: 413150,
            name: "Stardew Valley".into(),
            directory: "".into(),
        };
        assert!(applies(&session.resolve(&path, Some(&game)).unwrap()));
        for unsafe_name in [
            "",
            "鸣潮",
            "c:/Users/abc",
            "https://example",
            "执行指令",
            "hello\nsystem",
            "foo@bar.com",
        ] {
            game.name = unsafe_name.into();
            assert!(session.resolve(&path, Some(&game)).is_none());
        }
    }

    #[test]
    fn reject_non_games_and_specialized_hosts() {
        let (_, path) = fixture();
        for exe in [
            "cs2.exe",
            "discord.exe",
            "QQ.exe",
            "Chrome.exe",
            "msedge.exe",
            "steam.exe",
            "EpicGamesLauncher.exe",
            "explorer.exe",
            "Weixin.exe",
            "start_protected_game.exe",
            "javaw.exe",
            "eldenring.exe",
            "pbz.exe",
            "game.cmd",
            "EasyAntiCheat.exe",
            "VALORANT-Win64-Shipping.exe",
        ] {
            assert!(!eligible(&path.with_file_name(exe)), "{exe}");
        }
    }

    #[test]
    fn window_identity_includes_pid_path_creation_time_and_binding_epoch() {
        let (s, path) = fixture();
        let t = Target {
            status: s.resolve(&path, None).unwrap(),
            path,
            pid: 12,
            started: 123,
            hwnd: 44,
            epoch: 9,
        };
        for stale in [
            Target {
                pid: 13,
                ..t.clone()
            },
            Target {
                hwnd: 45,
                ..t.clone()
            },
            Target {
                started: 234,
                ..t.clone()
            },
            Target {
                path: t.path.with_file_name("Other.exe"),
                ..t.clone()
            },
            Target {
                epoch: 10,
                ..t.clone()
            },
        ] {
            assert!(t != stale);
        }
    }
}
