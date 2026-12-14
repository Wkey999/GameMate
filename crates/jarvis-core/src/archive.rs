//! 极简 ZIP 解包器与文件哈希。
//!
//! 只支持 stored(0) / deflate(8)——发布包与随附 Mod 包都是这两种，因此不必引入 `zip` crate。
//! 解包时会做路径穿越防护（拒绝 `..` / 绝对路径 / 盘符前缀），避免恶意压缩包写到目标目录外。

use std::io::Read;
use std::path::{Component, Path, PathBuf};

pub(crate) struct Entry {
    pub(crate) name: String,
    pub(crate) method: u16,
    comp_size: usize,
    local_offset: usize,
}

/// 解压整个 zip 到 `out_dir`，返回写出的文件数。
///
/// `strip_root_dir = true` 时会剥掉压缩包内共用的那一层顶层目录
/// （例如 `ModEngine-2.1.0.0-win64/xxx` → `xxx`），版本号变化也不用改调用方。
pub fn extract_zip(zip_path: &Path, out_dir: &Path, strip_root_dir: bool) -> Result<usize, String> {
    let raw = std::fs::read(zip_path).map_err(|e| format!("无法读取压缩包：{e}"))?;
    let entries = read_entries(&raw)?;
    let root_prefix = if strip_root_dir {
        common_root(&entries)
    } else {
        None
    };

    std::fs::create_dir_all(out_dir).map_err(|e| format!("无法创建解压目录：{e}"))?;
    let mut written = 0usize;

    for entry in &entries {
        let rel = match root_prefix.as_deref() {
            Some(prefix) => entry.name.strip_prefix(prefix).unwrap_or(&entry.name),
            None => entry.name.as_str(),
        };
        if rel.is_empty() {
            continue;
        }
        let Some(target) = safe_join(out_dir, rel) else {
            continue;
        };

        if entry.name.ends_with('/') {
            std::fs::create_dir_all(&target).map_err(|e| format!("无法创建目录 {rel}：{e}"))?;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("无法创建目录 {rel}：{e}"))?;
        }

        let body = entry_body(&raw, entry)?;
        let bytes = match entry.method {
            0 => body.to_vec(),
            8 => {
                let mut out = Vec::with_capacity(entry.comp_size * 3);
                flate2::read::DeflateDecoder::new(body)
                    .read_to_end(&mut out)
                    .map_err(|e| format!("解压 {rel} 失败：{e}"))?;
                out
            }
            other => return Err(format!("压缩包使用了不支持的压缩方式（{other}）。")),
        };
        std::fs::write(&target, &bytes).map_err(|e| format!("写入 {rel} 失败：{e}"))?;
        written += 1;
    }

    if written == 0 {
        return Err("压缩包里没有可解出的文件。".to_string());
    }
    Ok(written)
}

pub(crate) fn read_entries(raw: &[u8]) -> Result<Vec<Entry>, String> {
    let eocd = find_eocd(raw).ok_or_else(|| "不是有效的 zip 文件".to_string())?;
    let entry_count = read_u16(raw, eocd + 10)? as usize;
    let cd_offset = read_u32(raw, eocd + 16)? as usize;
    let mut cursor = cd_offset;
    let mut entries = Vec::with_capacity(entry_count);

    for _ in 0..entry_count {
        if read_u32(raw, cursor)? != 0x0201_4b50 {
            break;
        }
        let method = read_u16(raw, cursor + 10)?;
        let comp_size = read_u32(raw, cursor + 20)? as usize;
        let name_len = read_u16(raw, cursor + 28)? as usize;
        let extra_len = read_u16(raw, cursor + 30)? as usize;
        let comment_len = read_u16(raw, cursor + 32)? as usize;
        let local_offset = read_u32(raw, cursor + 42)? as usize;
        let name_bytes = raw
            .get(cursor + 46..cursor + 46 + name_len)
            .ok_or_else(|| "zip 目录损坏".to_string())?;
        entries.push(Entry {
            name: String::from_utf8_lossy(name_bytes).replace('\\', "/"),
            method,
            comp_size,
            local_offset,
        });
        cursor += 46 + name_len + extra_len + comment_len;
    }
    if entries.is_empty() {
        return Err("zip 目录为空。".to_string());
    }
    Ok(entries)
}

/// 所有条目共有的第一层目录（含结尾 `/`）。
fn common_root(entries: &[Entry]) -> Option<String> {
    let first = entries.first()?.name.split('/').next()?;
    if first.is_empty() {
        return None;
    }
    let prefix = format!("{first}/");
    entries
        .iter()
        .all(|entry| entry.name.starts_with(&prefix))
        .then_some(prefix)
}

pub(crate) fn entry_body<'a>(raw: &'a [u8], entry: &Entry) -> Result<&'a [u8], String> {
    let local = entry.local_offset;
    if raw.get(local..local + 4) != Some(&[0x50, 0x4b, 0x03, 0x04]) {
        return Err(format!("{} 的本地头损坏。", entry.name));
    }
    let name_len = read_u16(raw, local + 26)? as usize;
    let extra_len = read_u16(raw, local + 28)? as usize;
    let start = local + 30 + name_len + extra_len;
    raw.get(start..start + entry.comp_size)
        .ok_or_else(|| format!("{} 的数据区被截断。", entry.name))
}

fn safe_join(base: &Path, rel: &str) -> Option<PathBuf> {
    let mut target = base.to_path_buf();
    for component in Path::new(rel).components() {
        match component {
            Component::Normal(part) => target.push(part),
            Component::CurDir => {}
            // `..`、根目录、盘符前缀一律拒绝：压缩包不得写到 out_dir 之外。
            _ => return None,
        }
    }
    Some(target)
}

fn find_eocd(raw: &[u8]) -> Option<usize> {
    if raw.len() < 22 {
        return None;
    }
    let start = raw.len().saturating_sub(66_000);
    (start..=raw.len() - 4)
        .rev()
        .find(|&i| raw[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])
}

fn read_u16(raw: &[u8], at: usize) -> Result<u16, String> {
    raw.get(at..at + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| "zip 结构越界".to_string())
}

fn read_u32(raw: &[u8], at: usize) -> Result<u32, String> {
    raw.get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| "zip 结构越界".to_string())
}

/// 文件 SHA-256（小写 hex）。用于校验下载到的第三方压缩包。
pub fn sha256_file(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read as _;

    let mut file = std::fs::File::open(path).map_err(|e| format!("无法读取文件：{e}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|e| format!("读取文件失败：{e}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_join_rejects_escape_attempts() {
        let base = Path::new("C:/target");
        assert!(safe_join(base, "a/b.txt").is_some());
        assert!(safe_join(base, "../../evil.txt").is_none());
        assert!(safe_join(base, "a/../../evil.txt").is_none());
        assert!(safe_join(base, "C:/Windows/evil.txt").is_none());
    }

    #[test]
    fn common_root_requires_single_top_dir() {
        let entries = vec![
            Entry { name: "pkg/a.txt".into(), method: 0, comp_size: 0, local_offset: 0 },
            Entry { name: "pkg/b/c.txt".into(), method: 0, comp_size: 0, local_offset: 0 },
        ];
        assert_eq!(common_root(&entries).as_deref(), Some("pkg/"));

        let mixed = vec![
            Entry { name: "pkg/a.txt".into(), method: 0, comp_size: 0, local_offset: 0 },
            Entry { name: "other/b.txt".into(), method: 0, comp_size: 0, local_offset: 0 },
        ];
        assert_eq!(common_root(&mixed), None);
    }

    #[test]
    fn missing_eocd_is_rejected() {
        assert!(find_eocd(b"definitely not a zip file").is_none());
    }

    #[test]
    fn hex_is_lowercase_and_padded() {
        assert_eq!(hex(&[0x00, 0x0f, 0xff]), "000fff");
    }
}
