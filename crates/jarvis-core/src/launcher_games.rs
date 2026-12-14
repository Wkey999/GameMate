//! Non-Steam adapters. Only a foreground executable can consume a catalog result.
//! No window titles, paths, arguments or account data enter GameAttachStatus.
use crate::tools::media::is_reparse;
use quick_xml::{Reader, events::Event};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    thread::JoinHandle,
};

const LIMIT: u64 = 256 * 1024;
type Identity = (String, String);
type EpicIndex = HashMap<String, Option<Identity>>;

#[derive(Default)]
pub(super) struct Catalog {
    epic: EpicIndex,
    pending: Option<JoinHandle<EpicIndex>>,
    // Also cache misses: no repeated filesystem reads on speech or frame rechecks.
    last: Option<(PathBuf, Option<Identity>)>,
}

impl Catalog {
    fn poll_index(&mut self) {
        if self.pending.as_ref().is_some_and(JoinHandle::is_finished) {
            self.epic = self
                .pending
                .take()
                .and_then(|h| h.join().ok())
                .unwrap_or_default();
            self.last = None;
        }
    }

    pub(super) fn refresh(&mut self) {
        self.poll_index();
        self.last = None;
        if self.pending.is_none() {
            let Some(root) = std::env::var_os("ProgramData") else {
                return;
            };
            let manifests = PathBuf::from(root).join("Epic/EpicGamesLauncher/Data/Manifests");
            self.pending = std::thread::Builder::new()
                .name("epic-index".into())
                .spawn(move || epic_index(&manifests))
                .ok();
        }
    }

    pub(super) fn probe(&mut self, path: &Path) {
        self.poll_index();
        if self.last.as_ref().is_some_and(|(p, _)| p == path) {
            return;
        }
        let found = key(path).and_then(|k| {
            if let Some(entry) = self.epic.get(&k) {
                return entry.clone().filter(|_| plain_path(path));
            }
            local_identity(path)
        });
        self.last = Some((path.to_owned(), found));
    }

    pub(super) fn identity(&self, path: &Path) -> Option<Identity> {
        self.last.as_ref().filter(|(p, _)| p == path)?.1.clone()
    }
}

pub(super) fn is_store_id(id: &str) -> bool {
    id.split_once(':').is_some_and(|(source, digest)| {
        matches!(source, "epic" | "xbox" | "wegame")
            && digest.len() == 24
            && digest.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

fn identity(source: &str, id: &str, title: &str) -> Option<Identity> {
    let title = title.trim();
    if id.trim().is_empty() || id.len() > 256 || !super::universal::safe_name(title) {
        return None;
    }
    let lower = title.to_lowercase();
    if [
        "fortnite",
        "valorant",
        "league of legends",
        "英雄联盟",
        "穿越火线",
        "无畏契约",
        "三角洲行动",
        "绝地求生",
        "pubg",
        "apex legends",
        "彩虹六号",
        "overwatch",
        "反恐精英",
        "王者荣耀",
        "战地风云",
        "call of duty",
        "火箭联盟",
        "rocket league",
        "unreal tournament",
        "rainbow six",
        "delta force",
        "counter-strike",
        "crossfire",
        "naraka",
        "marvel rivals",
        "永劫无间",
        "守望先锋",
        "反作弊",
        "启动器",
        "launcher",
        "editor",
        "sdk",
    ]
    .iter()
    .any(|s| lower.contains(s))
    {
        return None;
    }
    let digest = format!("{:x}", Sha256::digest(id.as_bytes()));
    Some((format!("{source}:{}", &digest[..24]), title.to_owned()))
}

fn key(p: &Path) -> Option<String> {
    let s = p.to_str()?;
    if !p.is_absolute()
        || s.starts_with('\\')
        || s.split(['/', '\\']).any(|c| matches!(c, ".." | "."))
    {
        return None;
    }
    #[cfg(windows)]
    if !matches!(p.components().next(), Some(Component::Prefix(x)) if matches!(x.kind(), std::path::Prefix::Disk(_)))
    {
        return None;
    }
    Some(s.replace('\\', "/").to_lowercase())
}

// Reject redirects, network drives and malformed paths before reading local metadata.
fn plain_path(p: &Path) -> bool {
    if key(p).is_none() {
        return false;
    }
    #[cfg(windows)]
    {
        let Some(Component::Prefix(prefix)) = p.components().next() else {
            return false;
        };
        let std::path::Prefix::Disk(letter) = prefix.kind() else {
            return false;
        };
        let root = [letter as u16, 58, 92, 0];
        if unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) } != 3 {
            return false;
        }
    }
    let mut cur = PathBuf::new();
    for part in p.components() {
        cur.push(part);
        if let Component::Normal(n) = part {
            if n.to_string_lossy().contains(':')
                || !fs::symlink_metadata(&cur).is_ok_and(|m| !is_reparse(&m))
            {
                return false;
            }
        }
    }
    true
}

fn read(path: &Path) -> Option<String> {
    if !plain_path(path) {
        return None;
    }
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let mut text = String::new();
    fs::File::open(path)
        .ok()?
        .take(LIMIT + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() <= LIMIT as usize).then_some(text)
}

fn relative_exe(raw: &str) -> Option<PathBuf> {
    let path = PathBuf::from(raw.replace('\\', "/"));
    (!raw.contains(':')
        && raw.to_ascii_lowercase().ends_with(".exe")
        && path.components().all(|c| matches!(c, Component::Normal(_))))
    .then_some(path)
}

fn epic(raw: &str) -> Option<(String, Identity)> {
    let json: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    let get = |k: &str| json.get(k)?.as_str();
    let app = get("AppName")?;
    if json
        .get("bIsIncompleteInstall")
        .is_some_and(|v| v.as_bool() != Some(false))
        || get("MainGameAppName").is_some_and(|m| !m.is_empty() && m != app)
        || !json
            .get("AppCategories")?
            .as_array()?
            .iter()
            .any(|v| v == "games")
    {
        return None;
    }
    let root = Path::new(get("InstallLocation")?);
    root.file_name()?;
    let exe = root.join(relative_exe(get("LaunchExecutable")?)?);
    Some((key(&exe)?, identity("epic", app, get("DisplayName")?)?))
}

fn epic_index(folder: &Path) -> EpicIndex {
    let mut index = HashMap::new();
    if !plain_path(folder) {
        return index;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return index;
    };
    let mut budget = 16 * 1024 * 1024;
    for entry in entries.take(1024).flatten() {
        let path = entry.path();
        if !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("item"))
        {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if is_reparse(&meta) || meta.len() > LIMIT {
            continue;
        }
        if meta.len() > budget {
            break;
        }
        budget -= meta.len();
        let Some(text) = read(&path) else { continue };
        if let Some((path, game)) = epic(&text) {
            index
                .entry(path)
                .and_modify(|old: &mut Option<Identity>| {
                    if old.as_ref() != Some(&game) {
                        *old = None
                    }
                })
                .or_insert(Some(game));
        }
    }
    index
}

fn xbox(xml: &str, relative: &Path, folder: &str) -> Option<Identity> {
    let mut reader = Reader::from_str(xml.trim_start_matches('\u{feff}'));
    reader.config_mut().expand_empty_elements = true;
    let mut stack = Vec::new();
    let (mut app, mut name, mut selected) = (None, None, None);
    let mut root = false;
    loop {
        match reader.read_event().ok()? {
            Event::Start(tag) => {
                let tag_name = tag.name().as_ref().to_owned();
                if stack.len() > 24 {
                    return None;
                }
                let mut fields = HashMap::new();
                for attr in tag.attributes() {
                    let attr = attr.ok()?;
                    fields.insert(
                        attr.key.as_ref().to_owned(),
                        attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                            .ok()?
                            .into_owned(),
                    );
                }
                let get = |k: &str| fields.get(k).map(String::as_str);
                match (stack.len(), tag_name.as_str()) {
                    (0, "Game") if !root && get("configVersion") != Some("0") => root = true,
                    (0, _) => return None,
                    (1, "Identity") => app = Some(get("Name")?.to_owned()),
                    (1, "ShellVisuals") => name = get("DefaultDisplayName").map(str::to_owned),
                    (2, "Executable")
                        if stack.last().is_some_and(|s: &String| s == "ExecutableList") =>
                    {
                        if get("IsDevOnly").is_none_or(|d| d == "false" || d == "0")
                            && get("TargetDeviceFamily")
                                .is_none_or(|d| d.eq_ignore_ascii_case("PC"))
                            && relative_exe(get("Name")?)?
                                .to_str()?
                                .eq_ignore_ascii_case(&relative.to_str()?.replace('\\', "/"))
                        {
                            if selected.is_some() {
                                return None;
                            }
                            selected = Some(get("OverrideDisplayName").map(str::to_owned));
                        }
                    }
                    _ => {}
                }
                stack.push(tag_name);
            }
            Event::End(_) => {
                stack.pop()?;
            }
            Event::DocType(_) => return None,
            Event::Eof if stack.is_empty() => break,
            Event::Eof => return None,
            _ => {}
        }
    }
    let title = selected?
        .or(name)
        .filter(|n| !n.to_ascii_lowercase().starts_with("ms-resource:"));
    identity("xbox", &app?, title.as_deref().unwrap_or(folder))
}

fn local_identity(exe: &Path) -> Option<Identity> {
    for dir in exe.ancestors().skip(1).take(8) {
        let Some(folder) = dir.file_name().and_then(|v| v.to_str()) else {
            continue;
        };
        let parent = dir
            .parent()?
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if folder.eq_ignore_ascii_case("Content") || parent.eq_ignore_ascii_case("XboxGames") {
            let cfg = dir.join("MicrosoftGame.config");
            if let Some(text) = read(&cfg) {
                if !plain_path(exe) {
                    return None;
                }
                return xbox(
                    &text,
                    exe.strip_prefix(dir).ok()?,
                    if folder.eq_ignore_ascii_case("Content") {
                        parent
                    } else {
                        folder
                    },
                );
            }
        }
        if parent.eq_ignore_ascii_case("rail_apps") {
            let (title, id) = folder.strip_suffix(')')?.rsplit_once('(')?;
            if !(4..=12).contains(&id.len())
                || !id.bytes().all(|b| b.is_ascii_digit())
                || !plain_path(exe)
            {
                return None;
            }
            let stem = exe.file_stem()?.to_str()?.to_ascii_lowercase();
            let stem = stem.strip_suffix("-win64-shipping").unwrap_or(&stem);
            let matching = stem.eq_ignore_ascii_case(title.trim());
            let sdk = ["rail_api.dll", "rail_api64.dll"].iter().any(|f| {
                let sdk = exe.with_file_name(f);
                plain_path(&sdk) && sdk.is_file()
            });
            if !matching && !sdk {
                return None;
            }
            if [
                "tool",
                "report",
                "repair",
                "install",
                "config",
                "update",
                "server",
                "service",
                "editor",
                "benchmark",
                "diagnostic",
            ]
            .iter()
            .any(|word| stem.contains(word))
            {
                return None;
            }
            return identity("wegame", id, title);
        }
    }
    None
}

#[cfg(test)]
#[path = "launcher_games_tests.rs"]
mod tests;
