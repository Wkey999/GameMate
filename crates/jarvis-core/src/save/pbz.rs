//! Steam PBZ has its own PBZS container. Never interpret its bytes as UE properties.
use super::*;
use sha2::{Digest, Sha256};
use std::sync::{Mutex, RwLock};
use std::time::Duration;
static ROOT: RwLock<Option<PathBuf>> = RwLock::new(None);
static COPY: Mutex<()> = Mutex::new(());
const LIMIT: u64 = 32 * 1024 * 1024;

pub(crate) fn remember_install(path: Option<PathBuf>) {
    if let Ok(mut slot) = ROOT.write() {
        *slot = path
    }
}

fn valid(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && (32..=LIMIT).contains(&m.len()))
}
fn select(dir: &Path) -> Option<PathBuf> {
    for root in [
        dir.to_owned(),
        dir.join("Steam"),
        dir.join("Saved/SaveGames/Steam"),
        dir.join("ProjectPBZ/Saved/SaveGames/Steam"),
    ] {
        let direct = root.join("PBZSaveGame.sav");
        if valid(&direct) {
            return Some(direct);
        }
        if let Ok(children) = fs::read_dir(root) {
            let mut slots = children
                .flatten()
                .filter(|c| {
                    c.file_type().is_ok_and(|t| t.is_dir())
                        && c.file_name().to_str().is_some_and(|s| {
                            (5..=20).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
                        })
                })
                .map(|c| c.path().join("PBZSaveGame.sav"))
                .filter(|p| valid(p));
            if let Some(p) = slots.next() {
                // Do not guess which account is active.
                return slots.next().is_none().then_some(p);
            }
        }
    }
    None
}

pub(super) fn locate(cfg: &SaveIntegrationConfig) -> Option<PathBuf> {
    let custom = cfg.phantom_blade_zero_save_dir.trim();
    if !custom.is_empty() {
        let path = Path::new(custom);
        if path.is_file() {
            return valid(path).then(|| path.to_owned());
        }
        return select(path);
    }
    if !cfg.auto_detect_steam_vdf {
        return None;
    }
    let root = ROOT.read().ok()?.clone()?;
    select(&root.join("ProjectPBZ/Saved/SaveGames/Steam"))
}

fn verified_data(src: &Path, snap: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let load = |path: &Path| -> Result<Vec<u8>, String> {
        if !valid(path) {
            return Err("存档长度异常".into());
        }
        let mut buf = Vec::new();
        fs::File::open(path)
            .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut buf))
            .map_err(|_| "读取快照失败")?;
        if buf.len() as u64 > LIMIT {
            return Err("存档过大".into());
        }
        Ok(buf)
    };
    let data = load(snap)?;
    if Sha256::digest(&data) != Sha256::digest(load(src)?) {
        return Err("存档正在变化，请稍后重试".into());
    }
    Ok(data)
}
pub(super) fn summary(src: &Path) -> Result<SaveProgressSummary, String> {
    let _lock = COPY.lock().map_err(|_| "存档同步繁忙")?;
    if !valid(src) {
        return Err("主存档不可用".into());
    }
    let snap = copy_to_temp_snapshot(src, "phantom_blade_zero")?;
    let data = verified_data(src, &snap)?;
    if data.starts_with(b"GVAS") {
        return UnrealGvasAdapter::new("phantom_blade_zero", "《影之刃零》").parse_snapshot(&snap);
    }
    if !data.starts_with(b"PBZS") {
        return Err("无法确认影之刃零主存档格式".into());
    }
    Ok(SaveProgressSummary {
        game_id: "phantom_blade_zero".into(),
        character_name: None,
        character_level: None,
        playtime_minutes: None,
        region_name: None,
        recent_graces_or_checkpoints: vec![],
        key_flags: vec![],
        source_file: None,
        summary_line:
            "《影之刃零》检测到 PBZS 存档。仅确认文件存在，无法从中判断章节、位置或 Boss 状态。"
                .into(),
    })
}
pub(crate) fn asks(q: &str) -> bool {
    matches!(
        q.trim_matches([' ', '。', '？', '?', '！', '啊', '呀', '吗', '呢']),
        "存档了吗"
            | "存档了"
            | "存了"
            | "保存了"
            | "刚才存档了"
            | "自动存档了"
            | "上次存档是什么时候"
            | "上次存档多久了"
            | "什么时候存的档"
            | "多久没存档了"
            | "上次什么时候存档的"
            | "最近一次存档是什么时候"
            | "刚刚存档了"
            | "我存档了"
            | "游戏存档了"
    )
}
pub(crate) fn age_answer(cfg: &SaveIntegrationConfig) -> String {
    let Some(p) = locate(cfg) else {
        return "没能确定当前的影之刃零主存档，无法确认保存时间。".into();
    };
    let modified = || fs::metadata(&p).and_then(|m| m.modified()).ok();
    let before = modified();
    if summary(&p).is_err() || before != modified() {
        return "存档还没核对好，过几秒再问我。".into();
    }
    let Some(age) = before.and_then(|v| v.elapsed().ok()) else {
        return "存档时间异常，暂时不能确认。".into();
    };
    let ago = if age < Duration::from_secs(60) {
        format!("{} 秒", age.as_secs())
    } else if age < Duration::from_secs(3600) {
        format!("{} 分钟", age.as_secs() / 60)
    } else {
        format!("{} 小时", age.as_secs() / 3600)
    };
    format!("影之刃零的存档文件在约 {ago}前更新过。具体保存到哪一步还不能确认。")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires a local Steam PBZ installation and temporary verified snapshot"]
    fn local_steam_snapshot() {
        let dir=PathBuf::from(std::env::var_os("GAMEMATE_PBZ_ROOT").unwrap());
        let copy=PathBuf::from(std::env::var_os("GAMEMATE_PBZ_COPY").unwrap());
        remember_install(Some(dir));
        let src=locate(&SaveIntegrationConfig::default()).unwrap();
        let bytes=verified_data(&src,&copy).unwrap();
        assert!(bytes.starts_with(b"PBZS"));
        assert_eq!(src.file_name().unwrap(),"PBZSaveGame.sav");
    }
    #[test]
    fn only_one_main_slot_is_authoritative() {
        let root = std::env::temp_dir().join(format!(
            "gm-pbz-{}-{:?}",
            std::process::id(),
            std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
        ));
        let dir = root.join("ProjectPBZ/Saved/SaveGames/Steam/123456");
        fs::create_dir_all(dir.join("1RealTime")).unwrap();
        let p = dir.join("PBZSaveGame.sav");
        let dup = dir.join("1RealTime/newer.sav");
        fs::write(&p, [42u8; 64]).unwrap();
        fs::write(&dup, [43u8; 64]).unwrap();
        assert_eq!(select(&root), Some(p.clone()));
        assert!(verified_data(&p, &dup).is_err());
        fs::write(&dup, [42u8; 64]).unwrap();
        assert!(verified_data(&p, &dup).is_ok());
        let second = dir.parent().unwrap().join("987654");
        fs::create_dir(&second).unwrap();
        fs::copy(&p, second.join("PBZSaveGame.sav")).unwrap();
        assert!(select(&root).is_none());
        assert_eq!(select(&dir), Some(p));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn progress_is_not_a_save_timestamp_question() {
        assert!(asks("刚才存档了吗？"));
        assert!(!asks("怎么存档？"));
        assert!(!asks("第几章了？"));
    }
}
