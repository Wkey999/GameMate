#[cfg(test)]
pub(crate) mod tests;
use super::modpack::{Overview, safe};
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use std::{fs, io::Write, path::Path, time::Duration};
use url::Url;
type Result<T> = std::result::Result<T, &'static str>;
pub(super) const LIMIT: u64 = 100 * 1024 * 1024;
pub(super) const NETWORK: &str = "Modrinth 请求失败或响应异常，未安装。";
const INVALID: &str = "光影包路径或校验信息无效。";
const API: &str = "https://api.modrinth.com/v2/";
pub(super) const CDN: &str = "https://cdn.modrinth.com/data/";

#[derive(Clone, Debug)]
pub(crate) struct Proposal {
    pub instance: Overview,
    pub(crate) name: String,
    file: String,
    url: String,
    size: u64,
    sha512: Option<String>,
    sha1: Option<String>,
}
pub(super) fn id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
fn filename(s: &str) -> bool {
    let base = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !base.is_empty()
        && !s.starts_with(' ')
        && s.len() <= 180
        && s.to_ascii_lowercase().ends_with(".zip")
        && !s.contains("..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" ._+-()[]".contains(&b))
        && !matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !((base.starts_with("COM") || base.starts_with("LPT"))
            && base.len() == 4
            && base.as_bytes()[3].is_ascii_digit())
}
fn valid_url(url: &str, project: &str, version: &str, file: &str) -> bool {
    if !id(project) || !id(version) || !filename(file) {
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
pub(super) fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(concat!("GameMate/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(35))
        .build()
        .map_err(|_| NETWORK)
}
pub(super) async fn fetch(client: &reqwest::Client, url: Url, max: u64) -> Result<Vec<u8>> {
    let mut res = client.get(url).send().await.map_err(|e| {
        if e.is_timeout() { "连接 Modrinth 超时，请检查网络后再试。" }
        else if e.is_connect() { "无法连接 Modrinth，请检查网络后再试。" }
        else { NETWORK }
    })?;
    match res.status().as_u16() {
        429 => return Err("Modrinth 请求过于频繁，请稍后再试。"),
        403 => return Err("Modrinth 拒绝了此请求，未安装。"),
        _ => {}
    }
    if res.status() != 200 || res.content_length().is_some_and(|n| n > max) {
        return Err(NETWORK);
    }
    let mut data = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|_| NETWORK)? {
        if data.len() + chunk.len() > max as usize {
            return Err("下载超出大小上限。");
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}
fn api_url(path: &str, params: &[(&str, String)]) -> Result<Url> {
    if path != "search"
        && !matches!(path.split('/').collect::<Vec<_>>().as_slice(),["project",project,"version"] if id(project))
    {
        return Err(NETWORK);
    }
    let mut url = Url::parse(&format!("{API}{path}")).map_err(|_| NETWORK)?;
    if !url.as_str().starts_with(API) {
        return Err(NETWORK);
    }
    url.query_pairs_mut().extend_pairs(params);
    Ok(url)
}

pub(crate) fn missing_engine_hint(info: &Overview) -> Option<String> {
    if loaders(info).is_ok() {
        return None;
    }
    let ver = if info.version != "未知" {
        info.version.as_str()
    } else {
        return None;
    };
    let (engine, cmd) = match info.loader.as_str() {
        "Forge" => ("Oculus", "帮我装 Oculus"),
        "Fabric" | "Quilt" | "NeoForge" => ("Iris", "帮我装 Iris"),
        _ => return None,
    };
    Some(format!(
        "当前实例（{} {}）未检测到光影引擎。需要我先帮你装好 {} {} 的 {} 吗？直接说「{}」即可（装完需重启游戏再装光影）。",
        info.loader, ver, info.loader, ver, engine, cmd
    ))
}

pub(crate) fn loaders(info: &Overview) -> Result<Vec<&'static str>> {
    if info.version == "未知" || info.directory.is_empty() {
        return Err("请在游戏启动台选择可识别版本的 MC 实例。");
    }
    let mut out = vec![];
    // Modrinth indexes Oculus-compatible candidates under Iris, not Oculus.
    if info.engine.contains("iris") || info.engine.contains("oculus") {
        out.push("iris")
    }
    if info.engine.contains("optifine") {
        out.push("optifine")
    }
    if out.is_empty() {
        return Err(match info.loader.as_str() {
            "Forge" if info.engine.contains("embeddium") => "检测到 Embeddium，它只负责性能优化。当前没有光影引擎，请先核对并安装与此版本兼容的 Oculus，再重启游戏。还没下载光影包。",
            "Forge" => "未检测到光影引擎，请先核对该版本是否支持 Oculus + Embeddium 或 OptiFine。",
            "Fabric" | "NeoForge" => "未检测到光影引擎，请先核对该版本是否支持 Iris + Sodium。",
            _ => {
                "未检测到光影引擎。请按版本核实 Fabric/NeoForge 的 Iris + Sodium、Forge 的 Oculus + Embeddium 或 OptiFine。"
            }
        });
    }
    Ok(out)
}
fn select(info: &Overview, project: &str, name: &str, versions: &Value) -> Option<Proposal> {
    let allowed = loaders(info).ok()?;
    for v in versions.as_array()? {
        if v["project_id"] != project
            || !v["game_versions"]
                .as_array()?
                .contains(&json!(info.version))
            || !v["loaders"]
                .as_array()?
                .iter()
                .any(|l| allowed.iter().any(|a| l == *a))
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
        if !valid_url(url, project, v["id"].as_str()?, file) || !(4..=LIMIT).contains(&size) {
            continue;
        }
        let hash = |k: &str| f["hashes"][k].as_str().map(String::from);
        let (sha512, sha1) = (hash("sha512"), hash("sha1"));
        if sha512.is_none() && sha1.is_none() {
            continue;
        }
        return Some(Proposal {
            instance: info.clone(),
            name: super::modpack::clean(name),
            file: file.into(),
            url: url.into(),
            size,
            sha512,
            sha1,
        });
    }
    None
}
pub(crate) async fn search(info: &Overview, q: &str) -> Result<Proposal> {
    let client = client()?;
    search_with(info, q, move |url| {
        let client=client.clone();async move {
        serde_json::from_slice(&fetch(&client, url, 2 << 20).await?).map_err(|_| NETWORK)
    }})
    .await
}
async fn search_with<F: std::future::Future<Output = Result<Value>> + Send>(
    info: &Overview,
    q: &str,
    api: impl Fn(Url) -> F + Send + Sync,
) -> Result<Proposal> {
    let allowed = loaders(info)?;
    let recommend=q=="推荐";
    let q = if recommend {""} else if q=="轻量" {
        "lightweight"
    } else {
        q.trim()
    };
    if (!recommend && q.is_empty()) || q.len() > 120 || super::modpack::clean(q) != q || q.contains(':') {
        return Err("请提供简短光影名称。");
    }
    let facets = json!([
        ["project_type:shader"],
        [format!("versions:{}", info.version)]
    ]);
    let hits = api(api_url(
        "search",
        &[
            ("query", q.into()),
            ("facets", facets.to_string()),
            ("limit", "5".into()),
        ],
    )?)
    .await?;
    for hit in hits["hits"].as_array().ok_or(NETWORK)?.iter().take(5) {
        let Some(project) = hit["project_id"].as_str().filter(|p| id(p)) else {
            continue;
        };
        if hit["project_type"] != "shader" {
            continue;
        }
        let versions = api(api_url(
            &format!("project/{project}/version"),
            &[
                ("game_versions", json!([info.version]).to_string()),
                ("loaders", json!(allowed).to_string()),
            ],
        )?)
        .await?;
        if let Some(p) = select(
            info,
            project,
            hit["title"].as_str().unwrap_or(project),
            &versions,
        ) {
            return Ok(p);
        }
    }
    Err("未查到明确支持当前版本与光影引擎的文件。")
}
impl Proposal {
    pub(crate) fn preview(&self) -> String {
        let i = &self.instance;
        format!(
            "{} · {} · MC {} {} · 检出 {}（{}） · shaderpacks/{}",
            if i.name.is_empty(){"当前实例"}else{&i.name}, self.name, i.version, i.loader, i.engine,
            if i.engine.contains("oculus") { "Oculus 按 Iris 标签查找，兼容性需进游戏确认" } else { "前置版本需核实" }, self.file
        )
    }
    pub(crate) fn check(&self, current: &Overview) -> Result<()> {
        let i = &self.instance;
        if current.directory != i.directory
            || current.name != i.name
            || current.version != i.version
            || current.loader != i.loader
            || current.engine != i.engine
        {
            return Err("实例或前置已变化，请重新申请。");
        }
        let root = Path::new(&i.directory);
        let dir = root.join("shaderpacks");
        if root.iter().any(|p| p.eq_ignore_ascii_case("saves"))
            || !safe(root)
            || !filename(&self.file)
            || match fs::symlink_metadata(&dir) {
                Ok(m) => !m.is_dir() || !safe(&dir),
                Err(e) => e.kind() != std::io::ErrorKind::NotFound,
            }
        {
            return Err(INVALID);
        }
        if fs::symlink_metadata(dir.join(&self.file)).is_ok() {
            return Err("已有同名光影包，不覆盖。");
        }
        Ok(())
    }
    pub(crate) async fn download(&self) -> Result<Vec<u8>> {
        fetch(
            &client()?,
            Url::parse(&self.url).map_err(|_| INVALID)?,
            self.size.min(LIMIT),
        )
        .await
    }
    pub(crate) fn save(
        &self,
        current: &Overview,
        bytes: &[u8],
        valid: impl Fn() -> bool,
    ) -> Result<()> {
        if bytes.len() as u64 != self.size
            || self.size > LIMIT
            || !bytes.starts_with(b"PK\x03\x04")
            || self
                .sha512
                .as_ref()
                .is_some_and(|h| !format!("{:x}", Sha512::digest(bytes)).eq_ignore_ascii_case(h))
            || self.sha1.as_ref().is_some_and(|h| {
                !format!("{:x}", sha1::Sha1::digest(bytes)).eq_ignore_ascii_case(h)
            })
        {
            return Err("光影包大小、格式或哈希校验失败。");
        }
        self.check(current)?;
        let root = Path::new(&current.directory);
        let dir = root.join("shaderpacks");
        // Pin each Windows ancestor against rename/delete while creating the child.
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
            fs::create_dir(&dir).map_err(|_| INVALID)?
        }
        #[cfg(windows)]
        pins.push(pin(&dir)?);
        self.check(current)?;
        let target = dir.join(&self.file);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0);
        }
        let mut file = options
            .open(&target)
            .map_err(|_| "无法新建光影包，未覆盖文件。")?;
        let result = bytes.chunks(256 * 1024).try_for_each(|chunk| {
            if !valid() {
                return Err(std::io::Error::other("cancelled"));
            }
            file.write_all(chunk)
        });
        if result.and_then(|_| file.sync_all()).is_err() || !valid() {
            drop(file);
            let _ = fs::remove_file(target);
            return Err("写入光影包失败。");
        }
        Ok(())
    }
}
#[cfg(windows)]
pub(super) fn pin(p: &Path) -> Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    let f = fs::OpenOptions::new()
        .read(true)
        .access_mode(0x80)
        .share_mode(3)
        .custom_flags(0x02200000)
        .open(p)
        .map_err(|_| INVALID)?;
    if !safe(p) {
        return Err(INVALID);
    }
    Ok(f)
}
