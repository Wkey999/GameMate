//! Read-only stable-release metadata; never downloads or executes assets.
use serde::{Deserialize, Serialize};

pub const RELEASE_PREFIX: &str = "https://github.com/Wkey999/GameMate/";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_title: String,
    pub release_url: String,
    pub notes_preview: String,
    pub installer_name: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub installer_url: Option<String>,
}

pub fn is_release_link(url: &str) -> bool {
    if url == RELEASE_PREFIX.trim_end_matches('/') || url == format!("{RELEASE_PREFIX}releases") {
        return true;
    }
    let Some(path) = url.strip_prefix(RELEASE_PREFIX) else {
        return false;
    };
    let mut segments = path.split('/');
    let valid_tag = |tag: &str| tag.trim() == tag && version_parts(tag).is_some();
    match (
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
    ) {
        (Some("releases"), Some("tag"), Some(tag), None) => valid_tag(tag),
        (Some("releases"), Some("download"), Some(tag), Some(file)) => {
            valid_tag(tag)
                && segments.next().is_none()
                && file.to_ascii_lowercase().ends_with(".exe")
                && file
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
        }
        _ => false,
    }
}

fn version_parts(version: &str) -> Option<[u64; 3]> {
    let mut parts = version
        .trim()
        .strip_prefix('v')
        .unwrap_or(version.trim())
        .split('.');
    let mut result = [0; 3];
    for slot in &mut result {
        let part = parts.next()?;
        if part.is_empty()
            || !part.bytes().all(|b| b.is_ascii_digit())
            || (part.len() > 1 && part.starts_with('0'))
        {
            return None;
        }
        *slot = part.parse().ok()?;
    }
    parts.next().is_none().then_some(result)
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (version_parts(current), version_parts(latest)) {
        (Some(current), Some(latest)) => latest > current,
        _ => false,
    }
}

#[derive(Deserialize)]
struct ReleaseAsset {
    name: String,
    browser_download_url: Option<String>,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    published_at: Option<String>,
    name: Option<String>,
    html_url: String,
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

pub fn parse_latest_release_json(
    current_version: &str,
    raw_json: &str,
) -> Result<AppUpdateInfo, String> {
    let release: Release =
        serde_json::from_str(raw_json).map_err(|_| "无法解析 GitHub 发布信息")?;
    if release.draft || release.prerelease {
        return Err("仅检查正式发布版本".into());
    }
    if version_parts(&release.tag_name).is_none() {
        return Err("发布版本格式无效".into());
    }
    if release.html_url != format!("{RELEASE_PREFIX}releases/tag/{}", release.tag_name)
        || !is_release_link(&release.html_url)
    {
        return Err("发布地址不属于 GameMate 官方仓库".into());
    }
    let installer = release
        .assets
        .into_iter()
        .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"));
    let installer_url = installer.as_ref().and_then(|asset| {
        let url = asset.browser_download_url.as_ref()?;
        (is_release_link(url)
            && *url
                == format!(
                    "{RELEASE_PREFIX}releases/download/{}/{}",
                    release.tag_name, asset.name
                ))
        .then(|| url.clone())
    });
    let notes = release
        .body
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n");
    Ok(AppUpdateInfo {
        current_version: current_version.into(),
        has_update: is_newer_version(current_version, &release.tag_name),
        latest_version: release.tag_name.trim().trim_start_matches('v').into(),
        release_title: release
            .name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or(release.tag_name),
        release_url: release.html_url,
        notes_preview: notes.chars().take(600).collect(),
        installer_name: installer.map(|a| a.name),
        installer_url,
        published_at: release
            .published_at
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok())
            .map(|date| date.date_naive().to_string()),
    })
}

fn update_error(error: &str) -> &'static str {
    match error {
        "GET HTTP 403" | "GET HTTP 429" => "GitHub 请求受限，请稍后重试。",
        "GET HTTP 404" => "GitHub 暂无可用的正式版。",
        e if e.starts_with("GET HTTP ") => "GitHub 发布服务暂时不可用。",
        // ERROR_WINHTTP_TIMEOUT (12002) as rendered by windows::core::Error.
        e if e.to_ascii_lowercase().contains("0x80072ee2")
            || e.contains("12002")
            || e.contains("超时")
            || e.to_ascii_lowercase().contains("timed out") =>
        {
            "连接 GitHub 超时，请稍后重试。"
        }
        _ => "无法连接 GitHub，请检查网络或代理设置。",
    }
}

pub fn check_github_release_update(current_version: &str) -> Result<AppUpdateInfo, String> {
    // The shared WinHTTP session supplies User-Agent: GameMate/0.1.
    let raw = crate::brain::http::winhttp_get_text(
        "https://api.github.com/repos/Wkey999/GameMate/releases/latest",
    )
    .map_err(|error| update_error(&error))?;
    parse_latest_release_json(current_version, &raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_versions_only_compare_three_numeric_parts() {
        for (current, latest) in [
            ("1.4.0", "v1.5.0"),
            ("v1.5.0", "1.5.1"),
            ("1.9.9", "1.10.0"),
            ("1.99.99", "2.0.0"),
        ] {
            assert!(is_newer_version(current, latest));
        }
        for (current, latest) in [
            ("1.5.0", "v1.5.0"),
            ("1.5.0", "1.4.9"),
            ("1.4.0", "1.5.0-beta"),
            ("bad", "2.0.0"),
            ("1.0.0", "2.0"),
            ("1.0.0", "2.0.0.0"),
            ("1.0.0", "2.0.0+build"),
            ("1.0.0", "02.0.0"),
            ("1.0.0", "2.-1.0"),
        ] {
            assert!(!is_newer_version(current, latest), "{current} -> {latest}");
        }
    }

    fn release() -> serde_json::Value {
        serde_json::json!({"tag_name":"v1.5.0", "name":"GameMate 1.5", "html_url":format!("{RELEASE_PREFIX}releases/tag/v1.5.0"),
            "body":"好".repeat(650), "draft":false, "prerelease":false,
            "assets":[{"name":"notes.txt"},{"name":"GameMate_1.5.0.exe"}]})
    }

    #[test]
    fn parses_metadata_and_limits_unicode_notes() {
        let info = parse_latest_release_json("1.4.0", &release().to_string()).unwrap();
        assert!(info.has_update);
        assert_eq!(info.latest_version, "1.5.0");
        assert_eq!(info.installer_name.as_deref(), Some("GameMate_1.5.0.exe"));
        assert_eq!(info.notes_preview.chars().count(), 600);
        assert!(
            !parse_latest_release_json("1.5.0", &release().to_string())
                .unwrap()
                .has_update
        );
    }

    #[test]
    fn rejects_drafts_prereleases_and_foreign_urls() {
        for field in ["draft", "prerelease"] {
            let mut data = release();
            data[field] = true.into();
            assert!(parse_latest_release_json("1.0.0", &data.to_string()).is_err());
        }
        for url in [
            "https://example.com/a",
            "https://github.com.evil.test/Wkey999/GameMate/",
            "https://github.com/Wkey999/GameMate-other/",
            "https://github.com/Wkey999/GameMate/\n",
        ] {
            let mut data = release();
            data["html_url"] = url.into();
            assert!(parse_latest_release_json("1.0.0", &data.to_string()).is_err());
        }
        assert!(parse_latest_release_json("1.0.0", "not json").is_err());
    }

    #[test]
    fn release_date_and_matching_installer_are_optional() {
        let mut data = release();
        data["published_at"] = "2024-02-29T13:05:00Z".into();
        let url = format!("{RELEASE_PREFIX}releases/download/v1.5.0/GameMate_1.5.0.exe");
        data["assets"][1]["browser_download_url"] = url.clone().into();
        let info = parse_latest_release_json("1.6.0", &data.to_string()).unwrap();
        assert!(!info.has_update);
        assert_eq!(info.published_at.as_deref(), Some("2024-02-29"));
        assert_eq!(info.installer_url, Some(url));
        data["published_at"] = "2025-02-29T13:05:00Z".into();
        assert!(parse_latest_release_json("1.0.0", &data.to_string())
            .unwrap()
            .published_at
            .is_none());
    }

    #[test]
    fn untrusted_or_mismatched_downloads_are_hidden() {
        let mut data = release();
        for url in [
            "https://example.com/GameMate_1.5.0.exe".into(),
            format!("{RELEASE_PREFIX}releases/download/v1.5.0/GameMate_1.5.0.exe\n"),
            format!("{RELEASE_PREFIX}releases/download/v1.5.0/../evil.exe"),
            format!("{RELEASE_PREFIX}releases/download/v1.5.0/%2e%2e%2fevil.exe"),
            format!("{RELEASE_PREFIX}releases/download/v1.4.0/GameMate_1.5.0.exe"),
            format!("{RELEASE_PREFIX}releases/download/v1.5.0/other.exe"),
        ] {
            data["assets"][1]["browser_download_url"] = url.into();
            assert!(parse_latest_release_json("1.0.0", &data.to_string())
                .unwrap()
                .installer_url
                .is_none());
        }
        assert!(!is_release_link(&format!(
            "{RELEASE_PREFIX}releases/tag/../../evil"
        )));
    }

    #[test]
    fn safe_update_errors() {
        for (error, expected) in [
            ("GET HTTP 403", "受限"),
            ("GET HTTP 429", "受限"),
            ("GET HTTP 404", "正式版"),
            ("GET HTTP 500", "服务"),
            ("WinHttpReceiveResponse GET failed: (0x80072EE2)", "超时"),
            ("private detail (0x80072EE7)", "检查网络"),
        ] {
            assert!(update_error(error).contains(expected));
            assert!(!update_error(error).contains("private"));
        }
    }
}
