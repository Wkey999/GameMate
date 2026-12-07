//! Desktop-only result protection and saved-file validation. No shell or network work here.
use std::path::{Component, Path, PathBuf};

/// Replace known credentials first, then common credential formats without flattening lines.
pub(crate) fn redact_output(text: &str, secrets: &[String]) -> String {
    let mut result = text.to_owned();
    let mut known = secrets.iter().filter(|s| !s.is_empty()).collect::<Vec<_>>();
    known.sort_by_key(|s| std::cmp::Reverse(s.len()));
    for secret in known { result = result.replace(secret, "[redacted]"); }
    let mut protected = String::new();
    let mut private_key = false;
    for line in result.split_inclusive('\n') {
        let lower = line.to_ascii_lowercase();
        if lower.contains("-----begin ") && lower.contains("private key-----") { private_key = true; }
        if private_key {
            protected.push_str("[redacted]");
            if line.ends_with('\n') { protected.push('\n'); }
            if lower.contains("-----end ") && lower.contains("private key-----") { private_key = false; }
            continue;
        }
        // A credential assignment/header is safer to mask as a whole line. Keep its newline.
        if ["authorization:", "authorization=", "api_key", "api-key", "apikey", "access_token", "refresh_token", "client_secret", "password", "passwd", "cookie:", "set-cookie:", "bearer ", "token=", "token:", "token\":", "secret=", "secret:", "secret\":", "secret_access_key"]
            .iter().any(|label| lower.contains(label)) {
            protected.push_str("[redacted]");
            if line.ends_with('\n') { protected.push('\n'); }
            continue;
        }
        // Tokens embedded in prose/JSON/URLs: preserve surrounding punctuation and Unicode.
        for part in line.split_inclusive(|c: char| !(c.is_ascii_alphanumeric() || "_-./+=".contains(c))) {
            let token = part.trim_end_matches(|c: char| !(c.is_ascii_alphanumeric() || "_-./+=".contains(c)));
            let sensitive = ["sk-", "ghp_", "gho_", "github_pat_", "xoxb-", "xoxp-", "AKIA", "ASIA"]
                .iter().any(|prefix| token.starts_with(prefix))
                || (token.starts_with("eyJ") && token.matches('.').count() == 2 && token.len() > 24);
            if sensitive { protected.push_str("[redacted]"); protected.push_str(&part[token.len()..]); }
            else { protected.push_str(part); }
        }
    }
    super::bounded_utf8(protected.as_bytes())
}

fn reject_links(path: &Path) -> Result<(), String> {
    // Inspect every traversed parent, including the configured desktop and its ancestors.
    for ancestor in path.ancestors() {
        let metadata = std::fs::symlink_metadata(ancestor).map_err(|_| "文件已删除或桌面目录不可用。")?;
        if metadata.file_type().is_symlink() { return Err("为安全起见，不能打开链接文件或链接目录。".into()); }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 { return Err("为安全起见，不能打开重解析文件或目录。".into()); }
        }
    }
    Ok(())
}

pub(crate) fn validate_saved_output(path: &Path, desktop: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() || !desktop.is_absolute()
        || path.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        || !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md")) {
        return Err("只能打开已保存到桌面的 Markdown 文件。".into());
    }
    reject_links(desktop)?;
    reject_links(path)?;
    let desktop = desktop.canonicalize().map_err(|_| "系统桌面目录不可用。")?;
    let canonical = path.canonicalize().map_err(|_| "保存的文件已删除或无法访问。")?;
    // Path component comparison avoids Desktop-other prefix tricks.
    if !canonical.starts_with(&desktop) || !canonical.is_file() {
        return Err("文件不在系统桌面内，或不是正常文件。".into());
    }
    #[cfg(windows)]
    if canonical.components().skip(1).any(|c| c.as_os_str().to_string_lossy().contains(':')) {
        return Err("不能打开文件的备用数据流。".into());
    }
    Ok(canonical)
}
