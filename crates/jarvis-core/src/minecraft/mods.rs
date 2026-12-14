use super::modpack::{Overview, is_valid_mod_filename, safe, toggle_mod};
use super::shader::{CDN, LIMIT, NETWORK, client, fetch, id};
#[cfg(windows)]
use super::shader::pin;
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use std::{collections::HashSet, fs, io::Write, path::Path};
use url::Url;

type Result<T> = std::result::Result<T, &'static str>;

const API: &str = "https://api.modrinth.com/v2/";
const INVALID: &str = "Mod 路径或校验信息无效。";
const MAX_PROPOSAL_FILES: usize = 8;

#[derive(Clone, Debug)]
pub(crate) struct ModFile {
    pub(crate) name: String,
    pub(crate) file: String,
    pub(crate) url: String,
    pub(crate) size: u64,
    pub(crate) sha512: Option<String>,
    pub(crate) sha1: Option<String>,
    pub(crate) is_dependency: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ModInstallProposal {
    pub(crate) instance: Overview,
    pub(crate) primary_name: String,
    pub(crate) files: Vec<ModFile>,
}

#[derive(Clone, Debug)]
pub(crate) struct ModToggleProposal {
    pub(crate) instance: Overview,
    pub(crate) file_name: String,
    pub(crate) enable: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum McModAction {
    Install(ModInstallProposal),
    Toggle(ModToggleProposal),
}

impl McModAction {
    pub(crate) fn preview(&self) -> String {
        match self {
            Self::Install(p) => p.preview(),
            Self::Toggle(t) => t.preview(),
        }
    }
}

pub(crate) fn alias_query(raw: &str, loader: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "小地图" | "xaero" | "xaero小地图" | "xaeros minimap" => "xaeros-minimap".into(),
        "大地图" | "世界地图" | "xaero大地图" | "xaeros world map" => "xaeros-world-map".into(),
        "苹果皮" | "appleskin" => "appleskin".into(),
        "合成表" | "jei" => "jei".into(),
        "rei" => "rei".into(),
        "emi" => "emi".into(),
        "看方块" | "jade" => "jade".into(),
        "光影引擎" => match loader {
            "forge" => "oculus".into(),
            _ => "iris".into(),
        },
        "oculus" => "oculus".into(),
        "iris" => "iris".into(),
        "钠" | "sodium" => "sodium".into(),
        "embeddium" => "embeddium".into(),
        "鼠标手势" => "mouse-tweaks".into(),
        "一键整理" => "inventory-profiles-next".into(),
        _ => trimmed.to_owned(),
    }
}

pub(crate) fn modrinth_loader(info: &Overview) -> Result<&'static str> {
    if info.version == "未知" || info.directory.is_empty() {
        return Err("请在游戏启动台选择可识别版本的 MC 实例。");
    }
    match info.loader.as_str() {
        "Forge" => Ok("forge"),
        "NeoForge" => Ok("neoforge"),
        "Fabric" => Ok("fabric"),
        "Quilt" => Ok("quilt"),
        _ => Err("未识别当前实例的 Mod 加载器（Forge/NeoForge/Fabric/Quilt），请先在启动台确认实例类型。"),
    }
}

pub(crate) fn filename_jar(s: &str) -> bool {
    let base = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !base.is_empty()
        && is_valid_mod_filename(s)
        && s.to_ascii_lowercase().ends_with(".jar")
        && !matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !((base.starts_with("COM") || base.starts_with("LPT"))
            && base.len() == 4
            && base.as_bytes()[3].is_ascii_digit())
}

pub(crate) fn valid_jar_url(url: &str, project: &str, version: &str, file: &str) -> bool {
    if !id(project) || !id(version) || !filename_jar(file) {
        return false;
    }
    let prefix = format!("{CDN}{project}/versions/{version}/");
    let Some(raw) = url.strip_prefix(&prefix) else {
        return false;
    };
    let decoded = raw
        .replace("%20", " ")
        .replace("%2B", "+")
        .replace("%2b", "+")
        .replace("%5B", "[")
        .replace("%5D", "]");
    decoded == file && Url::parse(url).is_ok()
}

fn api_url(path: &str, params: &[(&str, String)]) -> Result<Url> {
    let valid_path = path == "search"
        || matches!(path.split('/').collect::<Vec<_>>().as_slice(), ["project", p] if id(p))
        || matches!(path.split('/').collect::<Vec<_>>().as_slice(), ["project", p, "version"] if id(p));
    if !valid_path {
        return Err(NETWORK);
    }
    let mut url = Url::parse(&format!("{API}{path}")).map_err(|_| NETWORK)?;
    if !url.as_str().starts_with(API) {
        return Err(NETWORK);
    }
    if !params.is_empty() {
        url.query_pairs_mut().extend_pairs(params);
    }
    Ok(url)
}

fn select_version<'a>(
    info: &Overview,
    loader: &str,
    project: &str,
    versions: &'a Value,
) -> Option<(&'a Value, ModFile)> {
    for v in versions.as_array()? {
        if v["project_id"] != project
            || !v["game_versions"].as_array()?.contains(&json!(info.version))
            || !v["loaders"].as_array()?.iter().any(|l| l == loader)
        {
            continue;
        }
        let files = v["files"].as_array()?;
        let f = files
            .iter()
            .find(|f| f["primary"] == true)
            .or_else(|| files.first())?;
        let file = f["filename"].as_str()?;
        let url = f["url"].as_str()?;
        let size = f["size"].as_u64()?;
        let ver_id = v["id"].as_str()?;
        if !valid_jar_url(url, project, ver_id, file) || !(4..=LIMIT).contains(&size) {
            continue;
        }
        let hash = |k: &str| f["hashes"][k].as_str().map(String::from);
        let (sha512, sha1) = (hash("sha512"), hash("sha1"));
        if sha512.is_none() && sha1.is_none() {
            continue;
        }
        return Some((
            v,
            ModFile {
                name: super::modpack::clean(project),
                file: file.into(),
                url: url.into(),
                size,
                sha512,
                sha1,
                is_dependency: false,
            },
        ));
    }
    None
}

fn norm_stem(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase()
}

fn already_installed(info: &Overview, candidates: &[&str]) -> bool {
    let installed: Vec<String> = info
        .mods_entries
        .iter()
        .filter(|m| m.enabled)
        .map(|m| norm_stem(m.file_name.trim_end_matches(".jar")))
        .collect();
    candidates.iter().any(|cand| {
        let c = norm_stem(cand);
        c.len() >= 3 && installed.iter().any(|inst| inst.contains(&c))
    })
}

pub(crate) async fn search(info: &Overview, q: &str) -> Result<ModInstallProposal> {
    let client = client()?;
    search_with(info, q, move |url| {
        let client = client.clone();
        async move { serde_json::from_slice(&fetch(&client, url, 2 << 20).await?).map_err(|_| NETWORK) }
    })
    .await
}

pub(crate) async fn search_with<F: std::future::Future<Output = Result<Value>> + Send>(
    info: &Overview,
    q: &str,
    api: impl Fn(Url) -> F + Send + Sync,
) -> Result<ModInstallProposal> {
    let loader = modrinth_loader(info)?;
    let query = alias_query(q, loader);
    if query.is_empty()
        || query.len() > 120
        || super::modpack::clean(&query) != query
        || query.contains(':')
    {
        return Err("请提供简短有效的 Mod 名称。");
    }
    let facets = json!([
        ["project_type:mod"],
        [format!("versions:{}", info.version)],
        [format!("categories:{loader}")]
    ]);
    let hits = api(api_url(
        "search",
        &[
            ("query", query),
            ("facets", facets.to_string()),
            ("limit", "5".into()),
        ],
    )?)
    .await?;

    for hit in hits["hits"].as_array().ok_or(NETWORK)?.iter().take(5) {
        let Some(project) = hit["project_id"].as_str().filter(|p| id(p)) else {
            continue;
        };
        if hit["project_type"] != "mod" {
            continue;
        }
        let versions = api(api_url(
            &format!("project/{project}/version"),
            &[
                ("game_versions", json!([info.version]).to_string()),
                ("loaders", json!([loader]).to_string()),
            ],
        )?)
        .await?;
        let Some((ver_val, mut primary_file)) = select_version(info, loader, project, &versions) else {
            continue;
        };
        let primary_name = super::modpack::clean(hit["title"].as_str().unwrap_or(project));
        primary_file.name = primary_name.clone();

        let mut files = vec![primary_file];
        let mut seen = HashSet::new();
        seen.insert(project.to_owned());

        if let Some(deps) = ver_val["dependencies"].as_array() {
            for dep in deps {
                if files.len() >= MAX_PROPOSAL_FILES {
                    break;
                }
                if dep["dependency_type"] != "required" {
                    continue;
                }
                let Some(dep_pid) = dep["project_id"].as_str().filter(|p| id(p)) else {
                    continue;
                };
                if !seen.insert(dep_pid.to_owned()) {
                    continue;
                }
                let Ok(dep_proj) = api(api_url(&format!("project/{dep_pid}"), &[])?).await else {
                    continue;
                };
                let dep_slug = dep_proj["slug"].as_str().unwrap_or(dep_pid);
                let dep_title = dep_proj["title"].as_str().unwrap_or(dep_slug);
                if already_installed(info, &[dep_slug, dep_title]) {
                    continue;
                }
                let Ok(dep_versions) = api(api_url(
                    &format!("project/{dep_pid}/version"),
                    &[
                        ("game_versions", json!([info.version]).to_string()),
                        ("loaders", json!([loader]).to_string()),
                    ],
                )?)
                .await
                else {
                    continue;
                };
                if let Some((_, mut dep_file)) = select_version(info, loader, dep_pid, &dep_versions) {
                    let stem = dep_file.file.trim_end_matches(".jar");
                    if already_installed(info, &[stem]) {
                        continue;
                    }
                    dep_file.name = super::modpack::clean(dep_title);
                    dep_file.is_dependency = true;
                    files.push(dep_file);
                }
            }
        }

        return Ok(ModInstallProposal {
            instance: info.clone(),
            primary_name,
            files,
        });
    }
    Err("未在 Modrinth 查到适配当前 MC 版本与加载器的 Mod。")
}

fn human_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KB", (bytes / 1024).max(1))
    }
}

impl ModInstallProposal {
    pub(crate) fn preview(&self) -> String {
        let i = &self.instance;
        let inst = if i.name.is_empty() { "当前实例" } else { &i.name };
        let items: Vec<String> = self
            .files
            .iter()
            .map(|f| {
                let tag = if f.is_dependency { "[前置依赖] " } else { "" };
                format!("{tag}mods/{} ({})", f.file, human_size(f.size))
            })
            .collect();
        format!(
            "{inst} · {} · MC {} {} · 安装 {} 项：{} · 安装后需重启游戏生效",
            self.primary_name,
            i.version,
            i.loader,
            self.files.len(),
            items.join("、")
        )
    }

    pub(crate) fn check(&self, current: &Overview) -> Result<()> {
        let i = &self.instance;
        if current.directory != i.directory
            || current.name != i.name
            || current.version != i.version
            || current.loader != i.loader
        {
            return Err("实例或版本已变化，请重新申请。");
        }
        let root = Path::new(&i.directory);
        let dir = root.join("mods");
        if root.iter().any(|p| p.eq_ignore_ascii_case("saves"))
            || !safe(root)
            || match fs::symlink_metadata(&dir) {
                Ok(m) => !m.is_dir() || !safe(&dir),
                Err(e) => e.kind() != std::io::ErrorKind::NotFound,
            }
        {
            return Err(INVALID);
        }
        for f in &self.files {
            if !filename_jar(&f.file) {
                return Err(INVALID);
            }
            if fs::symlink_metadata(dir.join(&f.file)).is_ok() {
                return Err("mods 目录已存在同名文件，未覆盖。");
            }
        }
        Ok(())
    }

    pub(crate) async fn download(&self) -> Result<Vec<(ModFile, Vec<u8>)>> {
        let c = client()?;
        let mut out = Vec::with_capacity(self.files.len());
        for f in &self.files {
            let url = Url::parse(&f.url).map_err(|_| INVALID)?;
            let bytes = fetch(&c, url, f.size.min(LIMIT)).await?;
            out.push((f.clone(), bytes));
        }
        Ok(out)
    }

    pub(crate) fn save(
        &self,
        current: &Overview,
        downloaded: &[(ModFile, Vec<u8>)],
        valid: impl Fn() -> bool,
    ) -> Result<()> {
        if downloaded.len() != self.files.len() {
            return Err("Mod 下载文件数不匹配。");
        }
        for (f, bytes) in downloaded {
            if bytes.len() as u64 != f.size
                || f.size > LIMIT
                || !bytes.starts_with(b"PK\x03\x04")
                || f.sha512
                    .as_ref()
                    .is_some_and(|h| !format!("{:x}", Sha512::digest(bytes)).eq_ignore_ascii_case(h))
                || f.sha1
                    .as_ref()
                    .is_some_and(|h| !format!("{:x}", sha1::Sha1::digest(bytes)).eq_ignore_ascii_case(h))
            {
                return Err("Mod 文件大小、格式或哈希校验失败。");
            }
        }
        self.check(current)?;
        let root = Path::new(&current.directory);
        let dir = root.join("mods");
        #[cfg(windows)]
        let mut pins = Vec::new();
        #[cfg(windows)]
        for p in root.ancestors().collect::<Vec<_>>().into_iter().rev() {
            pins.push(pin(p)?);
        }
        if !valid() {
            return Err("安装已取消。");
        }
        if !dir.exists() {
            fs::create_dir(&dir).map_err(|_| INVALID)?;
        }
        #[cfg(windows)]
        pins.push(pin(&dir)?);
        self.check(current)?;

        let mut written = Vec::new();
        for (f, bytes) in downloaded {
            let target = dir.join(&f.file);
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                options.share_mode(0);
            }
            let Ok(mut file) = options.open(&target) else {
                for p in written {
                    let _ = fs::remove_file(p);
                }
                return Err("无法新建 Mod 文件，未覆盖文件。");
            };
            let result = bytes.chunks(256 * 1024).try_for_each(|chunk| {
                if !valid() {
                    return Err(std::io::Error::other("cancelled"));
                }
                file.write_all(chunk)
            });
            if result.and_then(|_| file.sync_all()).is_err() || !valid() {
                drop(file);
                let _ = fs::remove_file(&target);
                for p in written {
                    let _ = fs::remove_file(p);
                }
                return Err("写入 Mod 文件失败。");
            }
            written.push(target);
        }
        Ok(())
    }
}

impl ModToggleProposal {
    pub(crate) fn preview(&self) -> String {
        let action = if self.enable { "恢复启用" } else { "停用" };
        let inst = if self.instance.name.is_empty() {
            "当前实例"
        } else {
            &self.instance.name
        };
        format!(
            "{inst} · {action} Mod：mods/{}（仅重命名 .jar / .jar.disabled，不删除文件，需重启游戏生效）",
            self.file_name
        )
    }

    pub(crate) fn execute(&self, current: &Overview) -> Result<String> {
        if current.directory != self.instance.directory {
            return Err("实例已变化，请重新申请。");
        }
        toggle_mod(&current.directory, &self.file_name, self.enable)
    }
}

pub(crate) fn resolve_installed_mod_file(info: &Overview, query: &str, enable: bool) -> Result<String> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Err("请指明要操作的 Mod 名称或文件名。");
    }
    let candidates: Vec<&super::modpack::ModEntry> = info
        .mods_entries
        .iter()
        .filter(|m| m.enabled != enable)
        .collect();
    if let Some(exact) = candidates
        .iter()
        .find(|m| m.file_name.to_ascii_lowercase() == q)
    {
        return Ok(exact.file_name.clone());
    }
    let norm_q = norm_stem(&q);
    let matches: Vec<&super::modpack::ModEntry> = candidates
        .into_iter()
        .filter(|m| {
            let lower = m.file_name.to_ascii_lowercase();
            lower.contains(&q) || (!norm_q.is_empty() && norm_stem(&lower).contains(&norm_q))
        })
        .collect();
    match matches.len() {
        0 => Err(if enable {
            "未在已停用列表中找到匹配的 .jar.disabled 文件。"
        } else {
            "未在已启用列表中找到匹配的 .jar 文件。"
        }),
        1 => Ok(matches[0].file_name.clone()),
        _ => Err("匹配到多个 Mod，请提供更精确的文件名或在启动台手动切换。"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::minecraft::modpack::ModEntry;

    pub(crate) fn fake_proposal(info: &Overview) -> ModInstallProposal {
        ModInstallProposal {
            instance: info.clone(),
            primary_name: "Jade".into(),
            files: vec![ModFile {
                name: "Jade".into(),
                file: "Jade-1.20.1-forge-11.9.2.jar".into(),
                url: "https://cdn.modrinth.com/data/nvQzSEkH/versions/ver1/Jade-1.20.1-forge-11.9.2.jar".into(),
                size: 16,
                sha512: None,
                sha1: None,
                is_dependency: false,
            }],
        }
    }

    #[test]
    fn already_installed_does_not_skip_api_deps_for_short_jar_name() {
        let info = Overview {
            mods_entries: vec![ModEntry {
                file_name: "api.jar".into(),
                enabled: true,
                size_bytes: 512,
                suspected_crash: false,
            }],
            ..Default::default()
        };
        assert!(!already_installed(&info, &["fabric-api", "Fabric API"]));
        assert!(already_installed(&info, &["api"]));
    }

    #[test]
    fn alias_maps_common_chinese_and_engine_names() {
        assert_eq!(alias_query("小地图", "forge"), "xaeros-minimap");
        assert_eq!(alias_query("苹果皮", "fabric"), "appleskin");
        assert_eq!(alias_query("合成表", "neoforge"), "jei");
        assert_eq!(alias_query("光影引擎", "forge"), "oculus");
        assert_eq!(alias_query("光影引擎", "fabric"), "iris");
        assert_eq!(alias_query("waystones", "forge"), "waystones");
    }

    #[tokio::test]
    async fn search_resolves_one_layer_required_dependency_and_skips_installed() {
        let info = Overview {
            directory: "C:/MC/instance".into(),
            name: "Demo".into(),
            version: "1.20.1".into(),
            loader: "Fabric".into(),
            mods_entries: vec![ModEntry {
                file_name: "fabric-api-0.92.2+1.20.1.jar".into(),
                enabled: true,
                size_bytes: 1024,
                suspected_crash: false,
            }],
            ..Default::default()
        };
        let proposal = search_with(&info, "钠", |url| {
            let s = url.as_str().to_owned();
            async move {
                if s.contains("/search") {
                    Ok(json!({
                        "hits": [{ "project_id": "AANobbMI", "project_type": "mod", "title": "Sodium" }]
                    }))
                } else if s.ends_with("/project/AANobbMI/version?game_versions=%5B%221.20.1%22%5D&loaders=%5B%22fabric%22%5D") {
                    Ok(json!([{
                        "id": "verSodium1",
                        "project_id": "AANobbMI",
                        "game_versions": ["1.20.1"],
                        "loaders": ["fabric"],
                        "dependencies": [
                            { "project_id": "P7dR8mSH", "dependency_type": "required" },
                            { "project_id": "DepMissing", "dependency_type": "required" },
                            { "project_id": "OptDep", "dependency_type": "optional" }
                        ],
                        "files": [{
                            "primary": true,
                            "filename": "sodium-fabric-0.5.11.jar",
                            "url": "https://cdn.modrinth.com/data/AANobbMI/versions/verSodium1/sodium-fabric-0.5.11.jar",
                            "size": 12,
                            "hashes": { "sha512": "abcd" }
                        }]
                    }]))
                } else if s.ends_with("/project/P7dR8mSH") {
                    Ok(json!({ "slug": "fabric-api", "title": "Fabric API" }))
                } else if s.ends_with("/project/DepMissing") {
                    Ok(json!({ "slug": "indium", "title": "Indium" }))
                } else if s.ends_with("/project/DepMissing/version?game_versions=%5B%221.20.1%22%5D&loaders=%5B%22fabric%22%5D") {
                    Ok(json!([{
                        "id": "verIndium1",
                        "project_id": "DepMissing",
                        "game_versions": ["1.20.1"],
                        "loaders": ["fabric"],
                        "dependencies": [],
                        "files": [{
                            "primary": true,
                            "filename": "indium-1.0.34.jar",
                            "url": "https://cdn.modrinth.com/data/DepMissing/versions/verIndium1/indium-1.0.34.jar",
                            "size": 10,
                            "hashes": { "sha512": "ef01" }
                        }]
                    }]))
                } else {
                    Err("unexpected url")
                }
            }
        })
        .await
        .unwrap();

        assert_eq!(proposal.primary_name, "Sodium");
        assert_eq!(proposal.files.len(), 2);
        assert_eq!(proposal.files[0].file, "sodium-fabric-0.5.11.jar");
        assert!(!proposal.files[0].is_dependency);
        assert_eq!(proposal.files[1].file, "indium-1.0.34.jar");
        assert!(proposal.files[1].is_dependency);
    }

    #[test]
    fn mod_save_verifies_hash_atomic_write_and_rejects_overwrite_or_traversal() {
        let dir_path = std::env::temp_dir().join(format!("gamemate-mods-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir_path);
        fs::create_dir_all(&dir_path).unwrap();
        let inst = dir_path.to_string_lossy().into_owned();
        let info = Overview {
            directory: inst.clone(),
            name: "Pack".into(),
            version: "1.20.1".into(),
            loader: "Forge".into(),
            ..Default::default()
        };
        let payload = b"PK\x03\x04dummy-jar-bytes".to_vec();
        let sha512 = format!("{:x}", Sha512::digest(&payload));
        let proposal = ModInstallProposal {
            instance: info.clone(),
            primary_name: "Jade".into(),
            files: vec![ModFile {
                name: "Jade".into(),
                file: "Jade-11.9.2.jar".into(),
                url: "https://cdn.modrinth.com/data/nvQzSEkH/versions/v1/Jade-11.9.2.jar".into(),
                size: payload.len() as u64,
                sha512: Some(sha512),
                sha1: None,
                is_dependency: false,
            }],
        };

        // Bad hash rejected
        let mut bad_bytes = payload.clone();
        bad_bytes[5] ^= 0xff;
        assert!(
            proposal
                .save(&info, &[(proposal.files[0].clone(), bad_bytes)], || true)
                .is_err()
        );

        // Valid save creates file
        proposal
            .save(&info, &[(proposal.files[0].clone(), payload.clone())], || true)
            .unwrap();
        assert!(dir_path.join("mods/Jade-11.9.2.jar").is_file());

        // Second save refuses to overwrite existing file
        assert!(
            proposal
                .save(&info, &[(proposal.files[0].clone(), payload)], || true)
                .is_err()
        );

        // Toggle disable & re-enable
        let disabled = toggle_mod(&inst, "Jade-11.9.2.jar", false).unwrap();
        assert_eq!(disabled, "Jade-11.9.2.jar.disabled");
        assert!(dir_path.join("mods/Jade-11.9.2.jar.disabled").is_file());
        assert!(!dir_path.join("mods/Jade-11.9.2.jar").exists());

        // Path traversal rejected
        assert!(toggle_mod(&inst, "../Jade-11.9.2.jar.disabled", true).is_err());

        let enabled = toggle_mod(&inst, "Jade-11.9.2.jar.disabled", true).unwrap();
        assert_eq!(enabled, "Jade-11.9.2.jar");
        assert!(dir_path.join("mods/Jade-11.9.2.jar").is_file());
        let _ = fs::remove_dir_all(&dir_path);
    }
}
