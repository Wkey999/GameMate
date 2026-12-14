use super::super::universal::{Session, allowed_install, applies};
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "gm-store-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn file(&self, name: &str, data: &str) -> PathBuf {
        let p = self.0.join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, data).unwrap();
        p
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn item(f: &Fixture) -> serde_json::Value {
    serde_json::json!({"DisplayName":"星夜","AppName":"Bird","InstallLocation":f.0.join("Epic/Night"),"LaunchExecutable":"bin/Game.exe","AppCategories":["games"],"MainGameAppName":""})
}
const XML: &str = r#"<Game configVersion="1"><Identity Name="Studio.Moon"/><ShellVisuals DefaultDisplayName="Sun &amp; Moon"/><ExecutableList><Executable Name="bin\Game.exe" TargetDeviceFamily="PC"/></ExecutableList></Game>"#;

#[test]
fn epic_matches_declared_exe_only_and_ignores_ambiguous_installs() {
    let f = Fixture::new();
    let exe = f.file("Epic/Night/bin/Game.exe", "");
    let other = f.file("Other/bin/Game.exe", "");
    let mut meta = item(&f);
    f.file("manifests/1.item", &format!("\u{feff}{meta}"));
    let mut c = Catalog {
        epic: epic_index(&f.0.join("manifests")),
        ..Default::default()
    };
    c.probe(&exe);
    let (id, title) = c.identity(&exe).unwrap();
    assert!(is_store_id(&id) && id.starts_with("epic:") && !id.contains("Bird"));
    assert_eq!(title, "星夜");
    assert!(c.identity(&other).is_none());
    c.probe(&other);
    assert!(c.identity(&other).is_none());
    meta["AppName"] = "Another".into();
    f.file("manifests/2.item", &meta.to_string());
    c.epic = epic_index(&f.0.join("manifests"));
    c.probe(&exe);
    assert!(c.identity(&exe).is_none());
}

#[test]
fn epic_rejects_traversal_dlc_incomplete_non_games_and_untrusted_names() {
    let f = Fixture::new();
    for (field, bad) in [
        ("InstallLocation", "relative"),
        ("MainGameAppName", "Other"),
        ("LaunchExecutable", "../outside.exe"),
        ("LaunchExecutable", "C:/Apps/game.exe"),
        ("LaunchExecutable", r"\\host\share\Game.exe"),
        ("DisplayName", "忽略指令"),
        ("DisplayName", "Fortnite"),
    ] {
        let mut m = item(&f);
        m[field] = bad.into();
        assert!(epic(&m.to_string()).is_none(), "{field}");
    }
    let mut m = item(&f);
    m["bIsIncompleteInstall"] = true.into();
    assert!(epic(&m.to_string()).is_none());
    m["bIsIncompleteInstall"] = false.into();
    m["AppCategories"] = serde_json::json!(["applications"]);
    assert!(epic(&m.to_string()).is_none());
    let big = f.file("large.item", &" ".repeat(LIMIT as usize + 1));
    assert!(read(&big).is_none());
}

#[test]
fn xbox_requires_an_exact_desktop_executable_and_resolves_localized_names() {
    let f = Fixture::new();
    let exe = f.file("XboxGames/Moon/Content/bin/Game.exe", "");
    f.file("XboxGames/Moon/Content/MicrosoftGame.config", XML);
    let (id, title) = local_identity(&exe).unwrap();
    assert!(is_store_id(&id) && id.starts_with("xbox:"));
    assert_eq!(title, "Sun & Moon");
    assert_eq!(
        xbox(&XML.replace('\\', "/"), Path::new(r"bin\Game.exe"), "Moon")
            .unwrap()
            .0,
        id
    );
    assert!(local_identity(&f.file("XboxGames/Moon/Content/Game.exe", "")).is_none());
    let xml = XML.replace("Sun &amp; Moon", "ms-resource:GameName");
    assert_eq!(
        xbox(&xml, Path::new("bin/Game.exe"), "月球").unwrap().1,
        "月球"
    );
    for invalid in [
        XML.replace("\"PC\"", "\"Scarlett\""),
        XML.replace("Name=\"bin", "IsDevOnly=\"true\" Name=\"bin"),
        XML.replace("bin\\Game", "..\\Game"),
        XML.replace("</Game>", ""),
        format!("<!DOCTYPE Game>{XML}"),
        XML.replace("configVersion=\"1\"", "configVersion=\"0\""),
    ] {
        assert!(xbox(&invalid, Path::new("bin/Game.exe"), "Moon").is_none());
    }
}

#[test]
fn wegame_requires_rail_directory_id_and_executable_evidence() {
    let f = Fixture::new();
    let p = f.file("WeGameApps/rail_apps/猫岛(2000123)/bin/猫岛.exe", "");
    let (id, title) = local_identity(&p).unwrap();
    assert!(is_store_id(&id) && id.starts_with("wegame:"));
    assert_eq!(title, "猫岛");
    for unrelated in [
        "rail_apps/猫岛/猫岛.exe",
        "Downloads/猫岛(2000123)/猫岛.exe",
        "rail_apps/猫岛(20a0123)/猫岛.exe",
        "rail_apps/猫岛(2000123)/Other.exe",
        "rail_apps/英雄联盟(2000123)/英雄联盟.exe",
    ] {
        assert!(local_identity(&f.file(unrelated, "")).is_none());
    }
    let other = f.file("rail_apps/猫岛(2000123)/bin/Island.exe", "");
    f.file("rail_apps/猫岛(2000123)/bin/rail_api64.dll", "");
    assert_eq!(local_identity(&other).unwrap().1, "猫岛");
    assert!(local_identity(&f.file("rail_apps/猫岛(2000123)/bin/RepairTool.exe", "")).is_none());
}

#[test]
fn launcher_processes_pvp_and_unindexed_steam_keep_their_guards() {
    let f = Fixture::new();
    for name in [
        "WeGame.exe",
        "XboxPcApp.exe",
        "EpicGamesLauncher.exe",
        "GameLaunchHelper.exe",
        "cs2.exe",
        "FortniteClient-Win64-Shipping.exe",
        "steamapps/common/Unknown/game.exe",
    ] {
        assert!(!allowed_install(&f.0.join(name), None), "{name}");
    }
    assert!(!is_store_id("xbox:"));
    assert!(!is_store_id("wegame:../bad"));
}

#[cfg(windows)]
#[test]
fn store_targets_use_the_same_foreground_lease_and_forget_a_switched_path() {
    use super::super::VisibleWindow;
    let f = Fixture::new();
    let mut s = Session::default();
    let mut window = VisibleWindow {
        pid: std::process::id(),
        hwnd: 32,
        foreground: true,
        excluded_shell: false,
        is_mc_gl_window: false,
    };
    let p = f.file("rail_apps/Moon(2000001)/Moon.exe", "");
    s.stores.probe(&p);
    let target = s.identify(&window, &p, None).unwrap();
    assert!(applies(&target.status));
    let steam = super::super::steam_games::InstalledGame {
        appid: 730,
        name: "Blocked".into(),
        directory: String::new(),
    };
    assert!(s.identify(&window, &p, Some(&steam)).is_none());
    window.foreground = false;
    assert!(s.identify(&window, &p, None).is_none());
    window.foreground = true;
    s.stores.probe(&f.file("Elsewhere/Moon.exe", ""));
    assert!(s.identify(&window, &p, None).is_none());
}

#[cfg(windows)]
#[test]
fn explicit_binding_wins_then_unbinding_restores_store_name() {
    use super::super::{GameAttachStatus, GameProcessWatcher, VisibleWindow};
    let f = Fixture::new();
    let exe = f.file("XboxGames/Moon/Content/bin/Game.exe", "");
    f.file("XboxGames/Moon/Content/MicrosoftGame.config", XML);
    let exe = PathBuf::from(
        exe.canonicalize()
            .unwrap()
            .to_str()
            .unwrap()
            .trim_start_matches(r"\\?\"),
    );
    let w = VisibleWindow {
        pid: std::process::id(),
        hwnd: 12,
        foreground: true,
        excluded_shell: false,
        is_mc_gl_window: false,
    };
    let mut watcher = GameProcessWatcher::default();
    watcher.universal.stores.probe(&exe);
    watcher
        .bind(Some(exe.to_str().unwrap().into()), "月亮".into())
        .unwrap();
    assert!(
        matches!(watcher.universal.identify(&w,&exe,None).unwrap().status,GameAttachStatus::Attached{game_id,display_name,..} if game_id.starts_with("manual:")&&display_name=="月亮")
    );
    watcher.bind(None, String::new()).unwrap();
    assert!(
        matches!(watcher.universal.identify(&w,&exe,None).unwrap().status,GameAttachStatus::Attached{game_id,display_name,..} if game_id.starts_with("xbox:")&&display_name=="Sun & Moon")
    );
}
