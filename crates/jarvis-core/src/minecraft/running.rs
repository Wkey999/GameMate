//! Resolve only the MC window selected by the watcher. No command line, account
//! information or process data is logged, cached, sent to the model or exposed by IPC.
use std::path::{Path, PathBuf};

#[cfg(windows)]
use windows::{
    Win32::{
        Foundation::{HLOCAL, LocalFree},
        System::{Com::*, Variant::VARIANT, Wmi::*},
        UI::Shell::CommandLineToArgvW,
    },
    core::{BSTR, PCWSTR, w},
};

#[cfg(windows)]
fn extract(line: &BSTR) -> Option<PathBuf> {
    let mut count = 0;
    // Windows quoting is significant for spaces, non-ASCII paths and escaped quotes.
    let argv = unsafe { CommandLineToArgvW(PCWSTR(line.as_ptr()), &mut count) };
    if argv.is_null() {
        return None;
    }
    struct Args(HLOCAL);
    impl Drop for Args {
        fn drop(&mut self) {
            unsafe {
                let _ = LocalFree(Some(self.0));
            }
        }
    }
    let _args = Args(HLOCAL(argv.cast()));
    let mut result = None;
    let mut iter = unsafe { std::slice::from_raw_parts(argv, count as usize) }.iter();
    while let Some(arg) = iter.next() {
        let raw = unsafe { arg.as_wide() };
        let flag = "--gameDir".encode_utf16();
        if !raw.iter().take(9).copied().eq(flag) {
            continue;
        }
        let val = match raw.get(9) {
            None => unsafe { iter.next()?.as_wide() },
            Some(61) => &raw[10..],
            _ => continue,
        };
        if result.is_some() || val.is_empty() {
            return None;
        }
        result = Some(PathBuf::from(String::from_utf16(val).ok()?));
    }
    result
}

#[cfg(windows)]
fn query(pid: u32, java_only: bool) -> Option<BSTR> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    // One read-only WMI query, never a process-memory read. Runs on a blocking thread.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let _com = Apartment;
        let locator: IWbemLocator =
            CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
        let empty = BSTR::new();
        let svc = locator
            .ConnectServer(
                &BSTR::from(r"ROOT\CIMV2"),
                &empty,
                &empty,
                &empty,
                0,
                &empty,
                None,
            )
            .ok()?;
        CoSetProxyBlanket(
            &svc,
            10,
            0,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
        .ok()?;
        let filter = if java_only {
            " AND (Name='javaw.exe' OR Name='java.exe')"
        } else {
            ""
        };
        let query = format!("SELECT CommandLine FROM Win32_Process WHERE ProcessId={pid}{filter}");
        let rows = svc
            .ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from(query.as_str()),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            )
            .ok()?;
        let mut row = [None];
        let mut n = 0;
        rows.Next(1200, &mut row, &mut n).ok().ok()?;
        let mut value = VARIANT::default();
        row[0]
            .as_ref()?
            .Get(w!("CommandLine"), 0, &mut value, None, None)
            .ok()?;
        BSTR::try_from(&value).ok()
    }
}

#[cfg(windows)]
pub(super) fn game_dir(pid: u32) -> Option<PathBuf> {
    let path = extract(&query(pid, true)?)?;
    let std::path::Component::Prefix(p) = path.components().next()? else {
        return None;
    };
    let std::path::Prefix::Disk(letter) = p.kind() else {
        return None;
    };
    let root = [letter as u16, 58, 92, 0];
    (path.is_absolute()
        && unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) } == 3)
        .then_some(path)
}

#[cfg(not(windows))]
pub(super) fn game_dir(_: u32) -> Option<PathBuf> {
    None
}

// Launchers may omit --gameDir. Ask who holds latest.log open, without reading
// its contents. We never call Restart Manager's shutdown or restart operations.
#[cfg(windows)]
pub(super) fn owns_log(pid: u32, root: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::RestartManager::*;
    let log = root.join("logs/latest.log");
    if !super::modpack::safe(&log) || !log.is_file() {
        return false;
    }
    let wide: Vec<u16> = log.as_os_str().encode_wide().chain([0]).collect();
    let mut session = 0;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    let mut entries = [RM_PROCESS_INFO::default(); 16];
    let mut count = entries.len() as u32;
    let (mut needed, mut reason) = (0, 0);
    unsafe {
        if RmStartSession(&mut session, 0, key.as_mut_ptr()) != 0 {
            return false;
        }
        let ok = RmRegisterResources(
            session,
            1,
            &wide.as_ptr(),
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
        ) == 0
            && RmGetList(
                session,
                &mut needed,
                &mut count,
                entries.as_mut_ptr(),
                &mut reason,
            ) == 0;
        RmEndSession(session);
        ok && entries
            .iter()
            .take(count as usize)
            .any(|p| p.Process.dwProcessId == pid)
    }
}
#[cfg(not(windows))]
pub(super) fn owns_log(_: u32, _: &Path) -> bool {
    false
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;
    #[test]
    fn only_game_dir_survives_windows_argument_parsing() {
        for input in [
            r#"javaw.exe --accessToken fixture --gameDir "D:\游戏 包\落幕曲" --uuid dummy"#,
            r#"java.exe "--gameDir=D:\游戏 包\落幕曲""#,
        ] {
            assert_eq!(
                extract(&BSTR::from(input)).unwrap(),
                Path::new(r"D:\游戏 包\落幕曲")
            );
        }
        for bad in [
            "java --gameDir",
            "java --gameDir A --gameDir B",
            "java -Darg=--gameDir=C:/demo",
            "java --gameDirExtra C:/demo",
        ] {
            assert!(extract(&BSTR::from(bad)).is_none());
        }
    }
    #[test]
    fn wmi_reads_only_selected_process_and_java_filter_rejects_test_runner() {
        assert!(query(std::process::id(), false).is_some());
        assert!(query(std::process::id(), true).is_none());
    }
}
