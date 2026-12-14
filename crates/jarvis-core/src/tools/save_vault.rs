//! One explicitly selected local directory. Never follow links or overwrite a snapshot.
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

type Result<T> = std::result::Result<T, &'static str>;
const UNSAFE: &str = "请选择具体的本机游戏存档目录，禁止系统、敏感目录、链接或嵌套备份";
const IO: &str = "存档读写失败，请检查权限、文件占用和磁盘空间";
const CHANGED: &str = "存档发生变化或校验失败，请停止保存后重试";
const LIMIT: &str = "最多 2048 项、12 层、共 2 GiB";
static NEXT: AtomicU64 = AtomicU64::new(0);

pub(crate) fn root() -> Result<PathBuf> {
    dirs::data_local_dir()
        .map(|p| p.join("GameMate").join("save-backups"))
        .ok_or(IO)
}

fn safe_name(name: &str) -> Result<()> {
    let n = name.to_lowercase();
    if n.ends_with([' ', '.'])
        || n.contains([':', '\\', '/', '~'])
        || n.chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        || matches!(
            n.split('.').next().unwrap_or("").trim(),
            "con" | "nul" | "prn" | "aux" | "conin$" | "conout$"
        )
        || n.starts_with('.')
        || matches!(
            n.as_str(),
            "windows"
                | "system32"
                | "program files"
                | "program files (x86)"
                | "programdata"
                | "system volume information"
                | "$recycle.bin"
                | "microsoft"
                | "credentials"
                | "google"
                | "mozilla"
                | "opera software"
                | "user data"
                | "keychains"
                | "passwords"
                | "cookies"
                | "login data"
                | "wallets"
                | "discord"
                | "telegram desktop"
                | "tdata"
                | "bravesoftware"
                | "vivaldi"
                | "keepass"
                | "bitwarden"
                | "1password"
                | "ssh"
                | "gnupg"
                | "crypto"
                | "protect"
                | "vault"
                | "secrets"
                | "sam"
                | "ntuser.dat"
                | "recovery"
                | "boot"
                | "perflogs"
                | "documents and settings"
        )
    {
        return Err(UNSAFE);
    }
    Ok(())
}

fn local(p: &Path) -> Result<()> {
    let raw = p.to_str().ok_or(UNSAFE)?;
    if !p.is_absolute() || raw.split(['/', '\\']).any(|v| matches!(v, "." | "..")) {
        return Err(UNSAFE);
    }
    #[cfg(windows)]
    {
        let Some(Component::Prefix(prefix)) = p.components().next() else {
            return Err(UNSAFE);
        };
        let std::path::Prefix::Disk(d) = prefix.kind() else {
            return Err(UNSAFE);
        };
        let drive = [d as u16, 58, 92, 0];
        if unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(drive.as_ptr()) } != 3 {
            return Err(UNSAFE);
        }
    }
    Ok(())
}

// Pin each ancestor against rename/deletion and inspect the handle itself on Windows.
fn pin(p: &Path, dir: bool) -> Result<File> {
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::*;
        o.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .share_mode(if dir {
                FILE_SHARE_READ | FILE_SHARE_WRITE
            } else {
                // Ordinary files must not lock out a game's writer or delete/rename request.
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
            });
        if dir {
            o.access_mode(FILE_READ_ATTRIBUTES);
        }
    }
    let meta = fs::symlink_metadata(p).map_err(|_| IO)?;
    #[cfg(windows)]
    if std::os::windows::fs::MetadataExt::file_attributes(&meta)
        & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
        != 0
    {
        return Err(UNSAFE);
    }
    if meta.is_symlink() {
        return Err(UNSAFE);
    }
    let f = o.open(p).map_err(|_| IO)?;
    let m = f.metadata().map_err(|_| IO)?;
    if (dir && !m.is_dir()) || (!dir && !m.is_file()) {
        return Err(UNSAFE);
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::*;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0
            || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || (!dir && info.nNumberOfLinks != 1)
        {
            return Err(UNSAFE);
        }
    }
    #[cfg(unix)]
    if !dir && std::os::unix::fs::MetadataExt::nlink(&m) != 1 {
        return Err(UNSAFE);
    }
    Ok(f)
}

enum Missing {
    Reject,
    AllowAbsentTarget,
    CreateTarget,
}

fn chain(p: &Path, missing: Missing) -> Result<Vec<File>> {
    local(p)?;
    let mut locks = vec![];
    for a in p.ancestors().collect::<Vec<_>>().into_iter().rev() {
        // Do not use exists()/metadata() here: they follow a junction, possibly to a UNC share.
        match fs::symlink_metadata(a) {
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                match missing {
                    // Never proceed with an unpinned source ancestor, even if it reappears.
                    Missing::Reject => return Err(CHANGED),
                    Missing::AllowAbsentTarget => break,
                    Missing::CreateTarget => fs::create_dir(a).map_err(|_| IO)?,
                }
            }
            Err(_) => return Err(IO),
        }
        locks.push(pin(a, true)?);
    }
    Ok(locks)
}
pub(crate) fn validate(src: &Path, dst: &Path) -> Result<()> {
    local(src)?;
    local(dst)?;
    let names = src
        .components()
        .filter_map(|c| {
            if let Component::Normal(n) = c {
                n.to_str()
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    for (i, n) in names.iter().enumerate() {
        // Only the game root in these two exact layouts may bypass the dot-name rule.
        if n.eq_ignore_ascii_case(".minecraft")
            && match &names[i + 1..] {
                [saves, _world] => saves.eq_ignore_ascii_case("saves"),
                [versions, _instance, saves, _world] => {
                    versions.eq_ignore_ascii_case("versions") && saves.eq_ignore_ascii_case("saves")
                }
                _ => false,
            }
        {
            continue;
        }
        safe_name(n)?;
    }
    let lower = |p: &Path| {
        PathBuf::from(
            p.to_string_lossy()
                .replace('/', "\\")
                .to_lowercase()
                .replace('\\', std::path::MAIN_SEPARATOR_STR),
        )
    };
    let (s, d) = (lower(src), lower(dst));
    if names.len() < 2
        || (names[0].eq_ignore_ascii_case("users") && names.len() <= 2)
        || matches!(
            names.last().unwrap().to_lowercase().as_str(),
            "desktop"
                | "documents"
                | "downloads"
                | "pictures"
                | "music"
                | "videos"
                | "appdata"
                | "local"
                | "locallow"
                | "roaming"
                | "saved games"
                | "users"
                | "temp"
                | "public"
                | "onedrive"
                | "gamemate"
                | "gamejarvis"
        )
        || s.starts_with(&d)
        || d.starts_with(&s)
        || dirs::home_dir().is_some_and(|h| lower(&h).starts_with(&s))
    {
        return Err(UNSAFE);
    }
    let _src = chain(src, Missing::Reject)?;
    let _dst = chain(dst, Missing::AllowAbsentTarget)?;
    if !src.is_dir() {
        return Err(IO);
    }
    Ok(())
}
pub(crate) fn open() -> Result<()> {
    let p = root()?;
    let _pins = chain(&p, Missing::AllowAbsentTarget)?;
    if !p.is_dir() {
        return Err("完成首次备份后即可打开");
    }
    #[cfg(windows)]
    {
        let shell = PathBuf::from(std::env::var_os("SystemRoot").ok_or(IO)?).join("explorer.exe");
        std::process::Command::new(shell)
            .arg(p)
            .spawn()
            .map_err(|_| IO)?;
        Ok(())
    }
    #[cfg(not(windows))]
    Err(IO)
}
// Ephemeral only. Do not include volume IDs, file IDs or timestamps in the manifest.
#[derive(Debug, PartialEq, Eq)]
struct Stamp {
    #[cfg(windows)]
    identity: (u32, u32, u32),
    bytes: u64,
    modified: std::time::SystemTime,
    created: Option<std::time::SystemTime>,
}

fn stamp(f: &File) -> Result<Stamp> {
    #[cfg(windows)]
    let identity = {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::*;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0
            || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || info.nNumberOfLinks != 1
        {
            return Err(CHANGED);
        }
        (
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        )
    };
    let metadata = f.metadata().map_err(|_| IO)?;
    Ok(Stamp {
        #[cfg(windows)]
        identity,
        bytes: metadata.len(),
        modified: metadata.modified().map_err(|_| IO)?,
        created: metadata.created().ok(),
    })
}

#[derive(Debug, PartialEq, serde::Serialize)]
struct Entry {
    #[serde(skip)]
    stamp: Stamp,
    path: PathBuf,
    bytes: u64,
    sha256: String,
}
#[derive(Debug)]
pub(crate) struct Plan {
    pub id: String,
    pub src: PathBuf,
    dst: PathBuf,
    files: Vec<Entry>,
    bytes: u64,
}
fn digest(
    path: &Path,
    mut input: File,
    before: &Stamp,
    mut out: impl Write,
    check: &dyn Fn() -> Result<()>,
) -> Result<String> {
    let bytes = before.bytes;
    let mut hash = Sha256::new();
    let mut buf = [0; 65536];
    let mut total = 0;
    loop {
        check()?;
        let n = input.read(&mut buf).map_err(|_| IO)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > bytes {
            return Err(CHANGED);
        }
        hash.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|_| IO)?;
    }
    // The same handle may still refer to the old object after an atomic replacement.
    // Reopen by name under the pinned ancestors as well as checking the handle.
    if total != bytes || stamp(&input)? != *before || stamp(&pin(path, false)?)? != *before {
        return Err(CHANGED);
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn scan(root: &Path, check: &dyn Fn() -> Result<()>) -> Result<(Vec<Entry>, u64)> {
    let mut files = vec![];
    let total = walk(root, check, |path, f, before| {
        let sha256 = digest(&root.join(&path), f, &before, std::io::sink(), check)?;
        files.push(Entry {
            bytes: before.bytes,
            stamp: before,
            path,
            sha256,
        });
        Ok(())
    })?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    if files.is_empty() {
        return Err("目录内没有存档文件");
    }
    Ok((files, total))
}

fn walk(
    root: &Path,
    check: &dyn Fn() -> Result<()>,
    mut visit: impl FnMut(PathBuf, File, Stamp) -> Result<()>,
) -> Result<u64> {
    let mut total = 0;
    let mut count = 0;
    let mut dirs = vec![(PathBuf::new(), vec![std::sync::Arc::new(pin(root, true)?)])];
    while let Some((rel, locks)) = dirs.pop() {
        let dir = locks.last().ok_or(IO)?;
        let modified = || dir.metadata().and_then(|m| m.modified()).map_err(|_| IO);
        let start = modified()?;
        for item in fs::read_dir(root.join(&rel)).map_err(|_| IO)? {
            check()?;
            count += 1;
            let item = item.map_err(|_| IO)?;
            safe_name(item.file_name().to_str().ok_or(UNSAFE)?)?;
            let path = rel.join(item.file_name());
            if count > 2048 || path.components().count() > 12 {
                return Err(LIMIT);
            }
            if item.file_type().map_err(|_| IO)?.is_dir() {
                let mut parents = locks.clone();
                parents.push(std::sync::Arc::new(pin(&item.path(), true)?));
                dirs.push((path, parents));
            } else {
                let f = pin(&item.path(), false)?;
                let before = stamp(&f)?;
                let bytes = before.bytes;
                if bytes > 2_147_483_648 - total {
                    return Err(LIMIT);
                }
                total += bytes;
                visit(path, f, before)?;
            }
        }
        if modified()? != start {
            return Err(CHANGED);
        }
    }
    Ok(total)
}

impl Plan {
    pub fn prepare(src: PathBuf, dst: PathBuf, check: &dyn Fn() -> Result<()>) -> Result<Self> {
        validate(&src, &dst)?;
        let _locks = chain(&src, Missing::Reject)?;
        let (files, bytes) = scan(&src, check)?;
        // The selected folder names this source. A short local suffix distinguishes
        // different games whose selected folders are both called e.g. SaveGames.
        let name: String = src
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(UNSAFE)?
            .chars()
            .take(24)
            .collect();
        let key = format!(
            "{:x}",
            Sha256::digest(src.to_str().ok_or(UNSAFE)?.as_bytes())
        );
        let id = format!(
            "vault-{}-{}-{}-{name}-{}",
            chrono::Local::now().format("%Y%m%d-%H%M%S-%3f"),
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            &key[..8]
        );
        Ok(Self {
            id,
            src,
            dst,
            files,
            bytes,
        })
    }
    pub fn preview(&self) -> String {
        format!(
            "L1 本地存档备份 · {} → {} · {} 个文件，共 {} 字节。仅复制一次，请确认执行或取消。",
            self.src.display(),
            self.dst.join(&self.id).display(),
            self.files.len(),
            self.bytes
        )
    }
    pub fn run(self, check: &dyn Fn() -> Result<()>) -> Result<()> {
        check()?;
        if !cfg!(windows) {
            return Err("仅支持 Windows 本机磁盘");
        }
        validate(&self.src, &self.dst)?;
        check()?;
        let _src = chain(&self.src, Missing::Reject)?;
        let _dst = chain(&self.dst, Missing::CreateTarget)?;
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            let p = self
                .dst
                .as_os_str()
                .encode_wide()
                .chain([0])
                .collect::<Vec<_>>();
            let mut free = 0;
            if unsafe {
                windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                    p.as_ptr(),
                    &mut free,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            } == 0
                || free < self.bytes + 256 * 1024 * 1024
            {
                return Err("备份空间不足或无法检查可用空间");
            }
        }
        check()?;
        let stage = self.dst.join(format!("{}.partial", self.id));
        let final_dir = self.dst.join(&self.id);
        fs::create_dir(&stage).map_err(|_| IO)?;
        // Incomplete directories are never published. Only clean our freshly created stage.
        let result = (|| {
            let staging = pin(&stage, true)?;
            let data = stage.join("files");
            fs::create_dir(&data).map_err(|_| IO)?;
            for e in &self.files {
                check()?;
                let src = self.src.join(&e.path);
                let dst = data.join(&e.path);
                let _parents = chain(src.parent().ok_or(IO)?, Missing::Reject)?;
                let _parents_out = chain(dst.parent().ok_or(IO)?, Missing::CreateTarget)?;
                let mut out = File::create_new(&dst).map_err(|_| IO)?;
                let input = pin(&src, false)?;
                if stamp(&input)? != e.stamp
                    || digest(&src, input, &e.stamp, &mut out, check)? != e.sha256
                {
                    return Err(CHANGED);
                }
                out.sync_all().map_err(|_| IO)?;
            }
            let _data = pin(&data, true)?;
            let copied = scan(&data, check)?.0;
            if copied.len() != self.files.len()
                || copied
                    .iter()
                    .zip(&self.files)
                    .any(|(a, b)| a.path != b.path || a.bytes != b.bytes || a.sha256 != b.sha256)
            {
                return Err(CHANGED);
            }
            let mut manifest = File::create_new(stage.join("manifest.json")).map_err(|_| IO)?;
            serde_json::to_writer_pretty(&mut manifest, &self.files).map_err(|_| IO)?;
            manifest.sync_all().map_err(|_| IO)?;
            drop(manifest);
            check()?;
            // Last full pass covers additions, deletions and content changes. Check identities
            // again for files that could have changed while hashing the rest of the tree.
            if scan(&self.src, check)?.0 != self.files {
                return Err(CHANGED);
            }
            // Enumerate afresh: a Windows directory iterator may have buffered its
            // listing before a game created a new save during the hash pass.
            let mut seen = 0;
            walk(&self.src, check, |path, _, current| {
                let i = self
                    .files
                    .binary_search_by(|entry| entry.path.cmp(&path))
                    .map_err(|_| CHANGED)?;
                if self.files[i].stamp != current {
                    return Err(CHANGED);
                }
                seen += 1;
                Ok(())
            })?;
            if seen != self.files.len() {
                return Err(CHANGED);
            }
            drop(_data);
            drop(staging);
            check()?;
            if !matches!(fs::symlink_metadata(&final_dir),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
            {
                return Err(IO);
            }
            fs::rename(&stage, final_dir).map_err(|_| IO)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(stage);
        }
        result
    }
}
