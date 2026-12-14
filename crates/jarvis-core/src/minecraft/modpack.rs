use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
    sync::{LazyLock, RwLock},
};
mod quests;
pub(crate) use quests::ordinal;
#[cfg(test)]
mod tests;

const FILE: u64 = 2 << 20;
const TOTAL: u64 = 32 << 20;
const UNKNOWN: &str = "未知";
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ModEntry {
    pub file_name: String,
    pub enabled: bool,
    pub size_bytes: u64,
    #[serde(default)]
    pub suspected_crash: bool,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Overview {
    pub directory: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub name_source: String,
    pub version: String,
    pub loader: String,
    pub mod_count: usize,
    pub chapters: usize,
    pub engine: String,
    pub notice: String,
    #[serde(default)]
    pub mods_entries: Vec<ModEntry>,
}
#[derive(Default, Debug)]
pub(crate) struct Pack {
    pub info: Overview,
    mods: Vec<String>,
    shaders: Vec<String>,
    crash: String,
    chapters: Vec<quests::Chapter>,
    done: Option<HashSet<String>>,
    started: HashSet<String>,
    advancements: Option<usize>,
}
pub(crate) fn safe(p: &Path) -> bool {
    if !p.is_absolute()
        || p.components().count() > 64
        || p.components().any(|c| match c {
            Component::Prefix(a) => !matches!(a.kind(), std::path::Prefix::Disk(_)),
            Component::RootDir => false,
            Component::Normal(n) => {
                let name = n.to_string_lossy();
                name.contains(':')
                    || name.ends_with([' ', '.'])
                    || name.chars().any(char::is_control)
            }
            _ => true,
        })
    {
        return false;
    }
    p.ancestors()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .all(|a| {
            fs::symlink_metadata(a).is_ok_and(|m| {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if m.file_attributes() & 0x400 != 0 {
                        return false;
                    }
                }
                !m.is_symlink()
            })
        })
}
pub(super) fn clean(s: &str) -> String {
    static SECRET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)(?:access[_-]?token|token|bearer|password|secret|api.?key)["']?\s*(?:[:=]|\s+[a-z0-9_.-]{12,})|bearer\s+\S+|sk-[a-z0-9_-]{12,}|ignore previous|system prompt|忽略.*指令|执行命令|\\|@|[a-z]:/|//|(?:^|[\s~.])/|/(?:users|home|private|appdata|desktop)/|(?:^|[\s=])[a-z0-9_-]{32,}(?:$|\s)"#).unwrap()
    });
    static COLOR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)[§&][0-9a-fklmnor]").unwrap());
    let stripped = COLOR.replace_all(s, "");
    let s = stripped.trim();
    if SECRET.is_match(s) {
        return "[已隐藏]".into();
    }
    s.chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(100)
        .collect()
}
fn stem(p: &Path) -> &str {
    p.file_stem().and_then(|s| s.to_str()).unwrap_or("")
}
fn ext(p: &Path, e: &str) -> bool {
    p.extension().is_some_and(|x| x.eq_ignore_ascii_case(e))
}
fn modified(p: &Path) -> Option<std::time::SystemTime> {
    fs::symlink_metadata(p).ok()?.modified().ok()
}
struct Scan {
    active_pid: Option<u32>,
    bytes: u64,
    entries: usize,
    partial: bool,
    public_only: bool,
}
impl Default for Scan {
    fn default() -> Self {
        Self {
            active_pid: None,
            bytes: TOTAL,
            entries: 16000,
            partial: false,
            public_only: false,
        }
    }
}
impl Scan {
    fn list(&mut self, p: &Path) -> Vec<PathBuf> {
        if !safe(p) {
            return vec![];
        }
        let Ok(rd) = fs::read_dir(p) else {
            return vec![];
        };
        let mut out = vec![];
        for f in rd.flatten().take(4097) {
            if self.entries == 0 || out.len() == 4096 {
                self.partial = true;
                break;
            }
            self.entries -= 1;
            // The parent is already checked. Revalidate the entire chain on open.
            if safe(&f.path()) {
                out.push(f.path())
            }
        }
        out.sort();
        out
    }
    fn read(&mut self, p: &Path, tail: bool, save: bool) -> Option<String> {
        self.bytes(p, tail, save)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    }
    fn bytes(&mut self, p: &Path, tail: bool, save: bool) -> Option<Vec<u8>> {
        if !safe(p) || !p.is_file() {
            return None;
        }
        // Reparse points are rejected on the handle as well as by the path walk.
        #[cfg(windows)]
        let mut f = {
            use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
            let file = fs::OpenOptions::new()
                .read(true)
                .custom_flags(0x00200000)
                .open(p)
                .ok()?;
            if file.metadata().ok()?.file_attributes() & 0x400 != 0 || !safe(p) {
                return None;
            }
            file
        };
        #[cfg(not(windows))]
        let mut f = fs::File::open(p).ok()?;
        let len = f.metadata().ok()?.len();
        let size = if tail { len.min(128 << 10) } else { len };
        let cost = size.saturating_mul(if save { 2 } else { 1 });
        if size > FILE || cost > self.bytes {
            self.partial = true;
            return None;
        }
        self.bytes -= cost;
        let mut bytes = Vec::new();
        f.seek(SeekFrom::Start(len - size)).ok()?;
        (&mut f).take(size).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 != size {
            return None;
        }
        // A temporary in-memory snapshot. Verify against a second read before parsing.
        if save {
            let hash = Sha256::digest(&bytes);
            f.rewind().ok()?;
            let mut verify = Sha256::new();
            std::io::copy(&mut f.take(size + 1), &mut verify).ok()?;
            if verify.finalize() != hash {
                return None;
            }
        }
        Some(bytes)
    }
    fn text(&mut self, p: &Path) -> String {
        self.read(p, false, false).unwrap_or_default()
    }
}
fn version_file(p: &Path) -> Option<PathBuf> {
    let name = p.file_name()?.to_str()?;
    Some(p.join(format!("{name}.json")))
}
fn instance(p: &Path) -> bool {
    safe(p)
        && p.is_dir()
        && (version_file(p).is_some_and(|file| safe(&file) && file.is_file())
            || [
                "options.txt",
                "crash-reports",
                "mods",
                "versions",
                "config/ftbquests",
                "config/betterquesting",
                "logs/latest.log",
                "shaderpacks",
                "saves",
            ]
            .iter()
            .any(|s| safe(&p.join(s))))
}
fn has_mods(p: &Path) -> bool {
    let mods = p.join("mods");
    safe(&mods) && mods.is_dir()
}
fn isolated_instance(p: &Path) -> bool {
    safe(p)
        && p.is_dir()
        && ["mods", "options.txt", "shaderpacks"]
            .iter()
            .any(|s| safe(&p.join(s)))
}
fn parse_hmcl_game_dirs(raw: &str) -> Vec<PathBuf> {
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return vec![];
    };
    let Some(configs) = v.get("configurations").and_then(|c| c.as_object()) else {
        return vec![];
    };
    configs
        .values()
        .filter_map(|cfg| cfg.get("gameDir").and_then(|d| d.as_str()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect()
}
fn parse_pcl_launch_folders(raw: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in raw.split('|') {
        let path_str = entry
            .split_once('>')
            .map(|(_, p)| p)
            .unwrap_or(entry)
            .trim()
            .trim_end_matches(['\\', '/']);
        if path_str.is_empty() {
            continue;
        }
        let p = PathBuf::from(path_str);
        out.push(p.join(".minecraft"));
        out.push(p);
    }
    out
}
#[cfg(windows)]
fn read_pcl_launch_folders() -> Option<String> {
    use windows::{
        Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW},
        core::PCWSTR,
    };
    let subkey: Vec<u16> = "Software\\PCL\0".encode_utf16().collect();
    let value: Vec<u16> = "LaunchFolders\0".encode_utf16().collect();
    let mut size: u32 = 0;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    if status.0 != 0 || size < 2 || size > 64 * 1024 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.0 != 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}
#[cfg(not(windows))]
fn read_pcl_launch_folders() -> Option<String> {
    None
}
static LAUNCHER_DIRS: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());

pub(crate) fn remember_launcher_dirs(dirs: Vec<PathBuf>) {
    if dirs.is_empty() {
        return;
    }
    if let Ok(mut slot) = LAUNCHER_DIRS.write() {
        for d in dirs {
            if !slot.contains(&d) {
                slot.push(d);
            }
        }
        if slot.len() > 16 {
            let drain = slot.len() - 16;
            slot.drain(0..drain);
        }
    }
}

fn remembered_launcher_dirs() -> Vec<PathBuf> {
    LAUNCHER_DIRS
        .read()
        .map(|slot| slot.clone())
        .unwrap_or_default()
}

fn shallow_mc_roots(s: &mut Scan, drive_root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for base in ["mc", "Minecraft", "PCL", "HMCL"] {
        let dir = drive_root.join(base);
        if !safe(&dir) || !dir.is_dir() {
            continue;
        }
        out.push(dir.join(".minecraft"));
        out.push(dir.clone());
        for sub in s.list(&dir).into_iter().take(32) {
            if sub.is_dir() {
                out.push(sub.join(".minecraft"));
                out.push(sub);
            }
        }
    }
    out
}

#[cfg(windows)]
fn fixed_drive_mc_roots(s: &mut Scan) -> Vec<PathBuf> {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    const DRIVE_FIXED: u32 = 3;
    let mut out = Vec::new();
    for letter in b'A'..=b'Z' {
        let drive: Vec<u16> = format!("{}:\\\0", letter as char).encode_utf16().collect();
        let kind = unsafe { GetDriveTypeW(drive.as_ptr()) };
        if kind == DRIVE_FIXED {
            let root = PathBuf::from(format!("{}:\\", letter as char));
            out.extend(shallow_mc_roots(s, &root));
        }
    }
    out
}

#[cfg(not(windows))]
fn fixed_drive_mc_roots(_s: &mut Scan) -> Vec<PathBuf> {
    Vec::new()
}

fn expand_versions(s: &mut Scan, root: &Path) -> Vec<PathBuf> {
    if has_mods(root) {
        return vec![];
    }
    s.list(&root.join("versions"))
        .into_iter()
        .filter(|p| isolated_instance(p))
        .collect()
}
fn discover_with_env(
    s: &mut Scan,
    manual: Option<&str>,
    app: &Path,
    user_profile: Option<&Path>,
    local_app: Option<&Path>,
    pcl_folders: Option<&str>,
    launcher_dirs: &[PathBuf],
    extra_roots: &[PathBuf],
) -> Result<PathBuf, &'static str> {
    if let Some(dir) = manual {
        let p = PathBuf::from(dir);
        if !instance(&p) {
            return Err("手选目录无效或含链接，请选择含 mods 或 options.txt 的实例目录。");
        }
        let expanded = expand_versions(s, &p);
        if expanded.len() > 1 {
            return Err("手选目录含多个实例，请直接选择具体版本目录。");
        }
        return Ok(expanded.into_iter().next().unwrap_or(p));
    }
    let mut roots = vec![app.join(".minecraft")];
    for base in [
        "PrismLauncher/instances",
        "ModrinthApp/profiles",
        ".minecraft/versions",
    ] {
        roots.extend(s.list(&app.join(base)).into_iter().take(256).map(|p| {
            if base.starts_with("Prism") {
                p.join(".minecraft")
            } else {
                p
            }
        }));
    }
    if let Some(up) = user_profile {
        roots.extend(
            s.list(&up.join("curseforge/minecraft/Instances"))
                .into_iter()
                .take(256),
        );
        let hmcl_user = up.join(".hmcl/hmcl.json");
        let raw = s.text(&hmcl_user);
        if !raw.is_empty() {
            roots.extend(parse_hmcl_game_dirs(&raw));
        }
    }
    if let Some(la) = local_app {
        roots.push(
            la.join("Packages/Microsoft.4297127D64EC6_8wekyb3d8bbwe/LocalCache/Local/.minecraft"),
        );
    }
    let hmcl_app = app.join(".hmcl/hmcl.json");
    let raw = s.text(&hmcl_app);
    if !raw.is_empty() {
        roots.extend(parse_hmcl_game_dirs(&raw));
    }
    if let Some(pcl) = pcl_folders {
        roots.extend(parse_pcl_launch_folders(pcl));
    }
    for dir in launcher_dirs {
        roots.push(dir.join(".minecraft"));
        roots.push(dir.clone());
    }
    roots.extend(extra_roots.iter().cloned());
    let mut candidates = HashSet::new();
    let mut seen = HashSet::new();
    for p in roots {
        if !seen.insert(p.clone()) || !instance(&p) {
            continue;
        }
        let children = expand_versions(s, &p);
        if children.is_empty() {
            candidates.insert(p.components().collect::<PathBuf>());
        } else {
            candidates.extend(children)
        }
    }
    if let Some(pid) = s.active_pid {
        if candidates.len() <= 16 {
            let mut owned = candidates.iter().filter(|p| super::running::owns_log(pid, p));
            if let Some(dir) = owned.next() && owned.next().is_none() {
                return Ok(dir.clone());
            }
        }
        return Err("检测到 MC 窗口，暂时无法从启动参数或运行日志核对目录。请等游戏加载完成，或手选当前版本目录。");
    }
    if candidates.len() > 1 || s.partial {
        return Err("多个候选或扫描不完整，无法核实运行实例，请在启动台手选具体目录。");
    }
    candidates
        .into_iter()
        .next()
        .ok_or("未发现 Minecraft Java 实例，请手选实例目录。")
}
fn running_pack(root: &Path) -> Option<Pack> {
    if !instance(root) || !(isolated_instance(root) || safe(&root.join("logs/latest.log"))) {
        return None;
    }
    // --gameDir is exact. Never descend into another version or use the newest save.
    let mut pack = populate(&mut Scan::default(), root);
    pack.info.notice = format!("已按运行中的 MC 启动目录识别。{}", pack.info.notice);
    Some(pack)
}

pub(crate) fn scan(manual: Option<&str>, active_pid: Option<u32>) -> Pack {
    if manual.is_some() {
        return scan_with_env(manual, Path::new(""), None, None, None, &[], &[]);
    }
    if let Some(pid) = active_pid && let Some(path) = super::running::game_dir(pid)
        && let Some(pack) = running_pack(&path) {
        return pack;
    }
    let app = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default();
    let user_profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let local_app = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let pcl_folders = read_pcl_launch_folders();
    let launcher_dirs = remembered_launcher_dirs();
    let mut scan_probe = Scan::default();
    let extra_roots = if manual.is_none() {
        fixed_drive_mc_roots(&mut scan_probe)
    } else {
        Vec::new()
    };
    let mut scan = Scan { active_pid, ..Default::default() };
    let root = discover_with_env(
        &mut scan, manual,
        &app,
        user_profile.as_deref(),
        local_app.as_deref(),
        pcl_folders.as_deref(),
        &launcher_dirs,
        &extra_roots,
    );
    match root {
        Ok(root) => {
            let mut pack = populate(&mut scan, &root);
            if active_pid.is_some() {
                pack.info.notice = format!("已按运行中的 MC 日志识别。{}", pack.info.notice);
            }
            pack
        }
        Err(reason) => {
            let mut pack = Pack::default();
            pack.info.notice = reason.into();
            pack
        }
    }
}
#[cfg(test)]
fn scan_at(manual: Option<&str>, app: &Path) -> Pack {
    scan_with_env(manual, app, None, None, None, &[], &[])
}
fn scan_with_env(
    manual: Option<&str>,
    app: &Path,
    user_profile: Option<&Path>,
    local_app: Option<&Path>,
    pcl_folders: Option<&str>,
    launcher_dirs: &[PathBuf],
    extra_roots: &[PathBuf],
) -> Pack {
    let mut s = Scan::default();
    let mut pack = Pack::default();
    let root = match discover_with_env(
        &mut s,
        manual,
        app,
        user_profile,
        local_app,
        pcl_folders,
        launcher_dirs,
        extra_roots,
    ) {
        Ok(p) => p,
        Err(e) => {
            pack.info.notice = e.into();
            return pack;
        }
    };
    populate(&mut s, &root)
}
fn populate(s: &mut Scan, root: &Path) -> Pack {
    let mut pack = Pack::default();
    let info = &mut pack.info;
    info.directory = root.components().collect::<PathBuf>().display().to_string();
    let mut hints = String::new();
    let mut authoritative = None;
    let mut launcher_id = String::new();
    let mut versions = s.list(&root.join("versions"));
    versions.retain(|p| version_file(p).is_some_and(|f| safe(&f)));
    if versions.len() > 1 {
        versions.clear()
    } // A shared root must not inherit a sibling version by mtime.
    for p in std::iter::once(root).chain(versions.iter().take(12).map(PathBuf::as_path)) {
        let Some(file) = version_file(p) else {
            continue;
        };
        let raw = s.text(&file);
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            let args = v["arguments"]["game"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            for pair in args.windows(2) {
                if pair[0] == "--fml.mcVersion" {
                    hints.push_str(&format!(" {} ", pair[1].as_str().unwrap_or_default()))
                }
            }
            for lib in v["libraries"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| l["name"].as_str())
            {
                if lib.starts_with("net.neoforged:neoforge:") {
                    authoritative = Some("NeoForge");
                    break;
                }
                if lib.starts_with("net.minecraftforge:forge:")
                    || lib.starts_with("net.minecraftforge:fmlloader:")
                {
                    authoritative = Some("Forge");
                    hints.push_str(&format!(" {} ", lib.split(':').nth(2).unwrap_or_default()));
                } else if lib.starts_with("net.fabricmc:fabric-loader:") {
                    authoritative.get_or_insert("Fabric");
                } else if lib.starts_with("org.quiltmc:quilt-loader:") {
                    authoritative = Some("Quilt");
                }
            }
            if authoritative.is_none() && args.iter().any(|v| v == "forgeclient") {
                authoritative = Some("Forge")
            }
            if p == root {
                launcher_id = v["id"].as_str().unwrap_or_default().to_string();
            }
            for k in ["inheritsFrom", "clientVersion", "minecraftVersion"] {
                if let Some(t) = v[k].as_str() {
                    hints.push_str(&format!(" {t} "))
                }
            }
            // Library versions (e.g. 1.19.0 of a utility) are not game versions.
            if p != root {
                hints.push_str(&format!(" {} ", v["id"].as_str().unwrap_or_default()))
            }
            break;
        }
    }
    let manifest: Value =
        serde_json::from_str(&s.text(&root.join("manifest.json"))).unwrap_or_default();
    let index: Value =
        serde_json::from_str(&s.text(&root.join("modrinth.index.json"))).unwrap_or_default();
    for v in [
        &manifest["minecraft"]["version"],
        &index["dependencies"]["minecraft"],
    ] {
        if let Some(v) = v.as_str() {
            hints.push_str(&format!(" {v} "))
        }
    }
    for (key, label) in [
        ("neoforge", "NeoForge"),
        ("forge", "Forge"),
        ("quilt-loader", "Quilt"),
        ("fabric-loader", "Fabric"),
    ] {
        if index["dependencies"][key].is_string()
            || manifest["minecraft"]["modLoaders"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|l| {
                    l["id"]
                        .as_str()
                        .is_some_and(|x| x.starts_with(&format!("{key}-")))
                })
        {
            authoritative.get_or_insert(label);
        }
    }
    static BCC: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?im)^\s*(?:modpackName|modpack_name|packName)\s*=\s*["']([^"'\r\n]+)["']"#)
            .unwrap()
    });
    static GENERIC: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:\.?minecraft|versions?|mods|game|instance[s]?|default|modpack|pack|整合包|我的世界|(?:forge|neoforge|fabric|quilt|loader|optifine|release|mc|[\d.\-_ +])+)$").unwrap()
    });
    let bcc = s.text(&root.join("config/bcc-common.toml"));
    let folder = root
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or_default();
    for (name, source) in [
        (
            BCC.captures(&bcc).map(|c| c.get(1).unwrap().as_str()),
            "bcc-common.toml",
        ),
        (manifest["name"].as_str(), "manifest.json"),
        (index["name"].as_str(), "modrinth.index.json"),
        (Some(launcher_id.as_str()), "启动器版本名"),
        (Some(folder), "实例目录名"),
    ] {
        let Some(n) = name else { continue };
        let n = clean(n);
        if !n.is_empty()
            && n.chars().count() <= 64
            && !n.contains(['/', ':', '[', ']'])
            && !GENERIC.is_match(&n)
        {
            info.name = n;
            info.name_source = source.into();
            break;
        }
    }
    let options = if s.public_only {
        String::new()
    } else {
        s.text(&root.join("options.txt"))
    };
    hints.push_str(&format!(" {launcher_id} "));
    hints.push_str(&format!(
        " {} ",
        root.file_name().unwrap_or_default().to_string_lossy()
    ));
    for line in options
        .lines()
        .filter(|l| l.starts_with("version:") || l.starts_with("minecraftVersion:"))
    {
        // Known release DataVersions from PrismarineJS/minecraft-data, pc/common/protocolVersions.json.
        let release = match line.strip_prefix("version:").map(str::trim) {
            Some("1343") => "1.12.2",
            Some("2975") => "1.18.2",
            Some("3120") => "1.19.2",
            Some("3465") => "1.20.1",
            Some("3700") => "1.20.4",
            Some("3839") => "1.20.6",
            Some("3953") => "1.21",
            Some("3955") => "1.21.1",
            Some("4189") => "1.21.4",
            Some("4440") => "1.21.8",
            _ => line,
        };
        hints.push_str(&format!(" {release} "))
    }
    static VERSION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:^|[^0-9.])(1\.(?:1[2-9]|[2-9][0-9])(?:\.[0-9]{1,2})?)(?:[^0-9]|$)").unwrap()
    });
    static SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)[_+ -](?:mc|v)?[0-9]|[_+ -](?:neo)?forge|[_+ -](?:quilt|fabric)").unwrap()
    });
    let mut names = HashSet::new();
    let mut mods_hint = String::new();
    let mut mod_entries: Vec<ModEntry> = Vec::new();
    for p in s
        .list(&root.join("mods"))
        .into_iter()
        .filter(|p| p.is_file())
    {
        let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = fname.to_ascii_lowercase();
        let enabled = if lower.ends_with(".jar") {
            true
        } else if lower.ends_with(".jar.disabled") {
            false
        } else {
            continue;
        };
        let size_bytes = fs::symlink_metadata(&p).map(|m| m.len()).unwrap_or(0);
        if mod_entries.len() < 400 {
            mod_entries.push(ModEntry {
                file_name: fname.to_owned(),
                enabled,
                size_bytes,
                suspected_crash: false,
            });
        }
        if enabled {
            info.mod_count += 1;
            let name = stem(&p).to_ascii_lowercase();
            mods_hint.push_str(&format!(" {name} "));
            let core = clean(SUFFIX.split(&name).next().unwrap_or(""));
            if !core.is_empty() && names.insert(core.clone()) && pack.mods.len() < 80 {
                pack.mods.push(core)
            }
        }
    }
    let metadata = hints.to_ascii_lowercase();
    // Mod release numbers are not trustworthy game versions.
    info.version = VERSION
        .captures(&hints)
        .map(|m| m[1].into())
        .unwrap_or_else(|| UNKNOWN.into());
    // A compatibility jar alone cannot decide between multiple loader families.
    let detect = |t: &str| {
        let mut found = ["NeoForge", "Quilt", "Fabric", "Forge"]
            .into_iter()
            .filter(|k| {
                if *k == "Forge" {
                    t.replace("neoforge", "").contains("forge")
                } else {
                    t.contains(&k.to_ascii_lowercase())
                }
            });
        found.next().filter(|_| found.next().is_none())
    };
    info.loader = authoritative
        .or_else(|| detect(&metadata))
        .or_else(|| detect(&mods_hint))
        .unwrap_or(if info.mod_count == 0 {
            "Vanilla"
        } else {
            UNKNOWN
        })
        .into();
    let has_iris = names.iter().any(|n| {
        !n.contains("compat")
            && !n.contains("flywheel")
            && (n == "iris"
                || n.starts_with("irisshaders")
                || n.starts_with("iris-shaders")
                || n.starts_with("iris_shaders"))
    });
    let has_oculus = names.iter().any(|n| {
        !n.contains("compat")
            && (n == "oculus" || n.starts_with("oculus-") || n.starts_with("oculus_"))
    });
    let has_optifine = names.iter().any(|n| n.starts_with("optifine"));
    let has_sodium = names
        .iter()
        .any(|n| n == "sodium" || n.starts_with("sodium-") || n.starts_with("sodium_"));
    let has_embeddium = names
        .iter()
        .any(|n| n == "embeddium" || n.starts_with("embeddium-") || n.starts_with("embeddium_"));
    info.engine = [
        (has_iris, "iris"),
        (has_oculus, "oculus"),
        (has_optifine, "optifine"),
        (has_sodium, "sodium"),
        (has_embeddium, "embeddium"),
    ]
    .into_iter()
    .filter_map(|(ok, label)| ok.then_some(label))
    .collect::<Vec<_>>()
    .join(" + ");
    if info.engine.is_empty() {
        info.engine = "未检测到".into()
    } else if !(has_iris || has_oculus || has_optifine) {
        info.engine.push_str("（仅性能组件，未检测到光影引擎）");
    } else if has_iris && !has_sodium {
        info.engine.push_str("（未检测到 Sodium）");
    } else if has_oculus && !has_embeddium {
        info.engine.push_str("（未检测到 Embeddium）");
    }
    if !s.public_only {
        pack.shaders = s
            .list(&root.join("shaderpacks"))
            .iter()
            .filter(|p| ext(p, "zip") || p.is_dir())
            .take(40)
            .map(|p| clean(stem(p)))
            .collect();
        let (crash_text, suspected_mods) = diagnose(s, root);
        pack.crash = crash_text;
        if !suspected_mods.is_empty() {
            for entry in &mut mod_entries {
                let lower = entry.file_name.to_ascii_lowercase();
                entry.suspected_crash = suspected_mods.iter().any(|m| {
                    let s = m.to_ascii_lowercase();
                    let s = s.trim_end_matches(".jar").trim();
                    s.len() >= 3 && lower.contains(s)
                });
            }
        }
    }
    mod_entries.sort_by(|a, b| {
        b.suspected_crash
            .cmp(&a.suspected_crash)
            .then_with(|| b.enabled.cmp(&a.enabled))
            .then_with(|| a.file_name.to_ascii_lowercase().cmp(&b.file_name.to_ascii_lowercase()))
    });
    mod_entries.truncate(200);
    pack.info.mods_entries = mod_entries;
    quests::load(s, root, &mut pack);
    pack.info.chapters = pack.chapters.len();
    if s.partial {
        pack.info.notice = "扫描达到上限，统计可能不完整".into()
    }
    pack
}
fn diagnose(s: &mut Scan, root: &Path) -> (String, Vec<String>) {
    let report = s
        .list(&root.join("crash-reports"))
        .into_iter()
        .filter(|p| ext(p, "txt") && stem(p).starts_with("crash-"))
        .max_by_key(|p| modified(p));
    let mut data = report.as_ref().map(|p| s.text(p)).unwrap_or_default();
    data.push('\n');
    data.push_str(
        &s.read(&root.join("logs/latest.log"), true, false)
            .unwrap_or_default(),
    );
    let time = Regex::new(r"\d{4}-\d\d-\d\d[ _T]\d\d[:.]\d\d[:.]\d\d").unwrap();
    let when = report
        .as_ref()
        .and_then(|p| time.find(stem(p)))
        .or_else(|| time.find(&data))
        .map(|m| m.as_str())
        .unwrap_or(UNKNOWN);
    let exception = Regex::new(r"\b[A-Za-z0-9_.]{1,90}(Exception|Error)\b").unwrap();
    let jar = Regex::new(r"(?i)\b([a-z0-9_.+-]{1,80})\.jar\b").unwrap();
    let mut facts: Vec<String> = vec![];
    let mut mods = vec![];
    let mut suspected = false;
    for l in data.lines().take(40000) {
        let l = l.trim();
        if let Some(m) = exception.find(l) {
            let class = clean(m.as_str());
            if facts.len() < 6 && !facts.contains(&class) {
                facts.push(class)
            }
        }
        for tag in ["ERROR", "FATAL", "Exception", "Mixins in Stacktrace:"] {
            if l.contains(tag) && !facts.iter().any(|f| f == tag) {
                facts.push(tag.into())
            }
        }
        if suspected
            || ["Mod File:", "Suspected Mods:", "Mixins in Stacktrace:"]
                .iter()
                .any(|k| l.contains(k))
        {
            let name = jar.captures(l).map(|m| m[1].to_owned()).or_else(|| {
                l.rsplit_once(':')
                    .map(|(_, v)| v)
                    .or(Some(l))
                    .and_then(|v| v.split_whitespace().next())
                    .filter(|v| {
                        v.chars()
                            .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
                    })
                    .map(str::to_owned)
            });
            if let Some(n) = name {
                if mods.len() < 5 {
                    mods.push(clean(&n))
                }
            }
        }
        suspected = l.ends_with("Suspected Mods:") || l.ends_with("Mixins in Stacktrace:");
    }
    let lower = data.to_ascii_lowercase();
    let mut causes = vec![];
    for (keys, label) in [
        (&["outofmemoryerror"][..], "内存不足"),
        (
            &[
                "unsupportedclassversionerror",
                "class file version",
                "requires java",
            ],
            "Java 版本不匹配",
        ),
        (
            &[
                "missing mandatory",
                "missing dependency",
                "not installed",
                "requires mod",
                "missingmods",
            ],
            "缺少前置",
        ),
        (
            &["incompatible", "version conflict", "wrong version"],
            "版本冲突",
        ),
        (
            &[
                "mixinapplyerror",
                "mixintransformererror",
                "mixin failed",
                "injectionerror",
            ],
            "Mixin 冲突",
        ),
    ] {
        if keys.iter().any(|k| lower.contains(k)) {
            causes.push(label)
        }
    }
    if facts.is_empty() && causes.is_empty() && mods.is_empty() {
        return ("未找到可核实的异常记录".into(), Vec::new());
    }
    (
        format!(
            "记录时间 {when}，异常标记 {:?}。疑似 Mod {:?}，可能原因 {:?}，仅推断，日志尾部可能属于其他启动。",
            facts, mods, causes
        ),
        mods,
    )
}

pub(crate) fn is_valid_mod_filename(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 180
        && !name.starts_with(' ')
        && !name.ends_with([' ', '.'])
        && !name.contains("..")
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains(':')
        && !name.chars().any(char::is_control)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" ._+-()[]".contains(&b))
}

pub(crate) fn toggle_mod(
    instance_dir: &str,
    file_name: &str,
    enable: bool,
) -> Result<String, &'static str> {
    if instance_dir.is_empty() || !is_valid_mod_filename(file_name) {
        return Err("Mod 文件名或实例路径无效。");
    }
    let root = Path::new(instance_dir);
    if root.iter().any(|p| p.eq_ignore_ascii_case("saves")) || !safe(root) || !root.is_dir() {
        return Err("MC 实例路径无效或含符号链接。");
    }
    let mods_dir = root.join("mods");
    if !safe(&mods_dir) || !mods_dir.is_dir() {
        return Err("未找到有效 mods 目录。");
    }
    let lower = file_name.to_ascii_lowercase();
    let target_name = if enable {
        if !lower.ends_with(".jar.disabled") {
            return Err("只能恢复启用 .jar.disabled 文件。");
        }
        file_name[..file_name.len() - ".disabled".len()].to_owned()
    } else {
        if !lower.ends_with(".jar") {
            return Err("只能停用 .jar 文件。");
        }
        format!("{file_name}.disabled")
    };
    if !is_valid_mod_filename(&target_name) {
        return Err("目标文件名无效。");
    }
    let src = mods_dir.join(file_name);
    let dst = mods_dir.join(&target_name);
    if !safe(&src) || !src.is_file() {
        return Err("未找到目标 Mod 文件或路径不安全。");
    }
    if fs::symlink_metadata(&dst).is_ok() {
        return Err("mods 目录已存在目标同名文件，未覆盖。");
    }
    fs::rename(&src, &dst).map_err(|_| "重命名 Mod 文件失败（请确认游戏未占用该文件）。")?;
    Ok(target_name)
}
impl Pack {
    pub(crate) fn summarize_modpack(&self) -> String {
        let i = &self.info;
        if i.directory.is_empty() {
            return i.notice.clone();
        }
        format!(
            "{}。MC Java {} {}，{} 个 Mod，{} 章，光影前置 {}。{} {}",
            if i.name.is_empty() {
                "整合包名未知".to_string()
            } else {
                format!("整合包显示名「{}」（来源：{}）", i.name, i.name_source)
            },
            i.version,
            i.loader,
            i.mod_count,
            i.chapters,
            i.engine,
            self.progress(),
            i.notice
        )
    }
    pub(crate) fn query_modpack_guide(&self, query: &str) -> String {
        if self.info.directory.is_empty() {
            return self.info.notice.clone();
        }
        match query.to_ascii_lowercase().as_str() {
            q if asks_name(q) => self.summarize_modpack(),
            "overview" => self.summarize_modpack(),
            "mods" | "mod列表" | "mod 列表" | "模组列表" => format!(
                "共 {} 个 Mod（最多列 80 种）：{}。光影包：{}",
                self.info.mod_count,
                self.mods.join(", "),
                self.shaders.join(", ")
            ),
            "crash" | "崩溃" => self.crash.clone(),
            _ => self.guide(query),
        }
    }
}

pub(crate) fn asks_name(q: &str) -> bool {
    q.contains("整合包")
        && ["哪个", "什么包", "叫什么", "名字", "名称", "什么整合包"]
            .iter()
            .any(|w| q.contains(w))
}
