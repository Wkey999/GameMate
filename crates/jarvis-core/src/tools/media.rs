//! Native media bus and a closed search-URI vocabulary. No keys, subprocesses or network calls.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaPlatform {
    #[default]
    Auto,
    Netease,
    QqMusic,
    Spotify,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaAction {
    Play,
    Pause,
    TogglePlayPause,
    Next,
    Previous,
    NowPlaying,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaControlConfig {
    pub enabled: bool,
    pub preferred_player: MediaPlatform,
    pub allow_deeplink_in_game: bool,
}
impl Default for MediaControlConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            preferred_player: MediaPlatform::Auto,
            allow_deeplink_in_game: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaPlayerDetection {
    pub platform: MediaPlatform,
    pub installed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaStatus {
    pub available: bool,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub source_app: String,
    pub detected_players: Vec<MediaPlayerDetection>,
}

pub trait MediaBackend: Send + Sync {
    // Host calls these only on a blocking worker. Windows objects never cross that worker.
    fn snapshot(&self) -> Result<MediaStatus, &'static str>;
    fn control(&self, action: MediaAction) -> Result<(), &'static str>;
    fn detect_players(&self) -> Vec<MediaPlayerDetection>;
    fn open_uri(&self, uri: &str) -> Result<(), &'static str>;
}

pub struct NativeMediaBackend;
/// Safe default for synthetic runtimes: it never probes or operates the user's OS.
pub struct UnavailableMediaBackend;
impl MediaBackend for UnavailableMediaBackend {
    fn snapshot(&self) -> Result<MediaStatus, &'static str> {
        Ok(MediaStatus::default())
    }
    fn control(&self, _: MediaAction) -> Result<(), &'static str> {
        Err("media_unavailable")
    }
    fn detect_players(&self) -> Vec<MediaPlayerDetection> {
        Vec::new()
    }
    fn open_uri(&self, _: &str) -> Result<(), &'static str> {
        Err("media_unavailable")
    }
}

/// Match both Win32 executable IDs and packaged AUMIDs (including vendor/package suffixes).
pub fn is_music_app(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    [
        "qqmusic",
        "cloudmusic",
        "neteasecloudmusic",
        "spotify",
        "kugou",
        "kwmusic",
        "applemusic",
        "foobar2000",
    ]
    .iter()
    .any(|needle| id.contains(needle))
        || (id.contains("tencent") && id.contains("music"))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionPlayback {
    Playing,
    Paused,
    Other,
}

pub fn session_rank(id: &str, playback: SessionPlayback, current: bool) -> u8 {
    if is_music_app(id) && playback == SessionPlayback::Playing {
        0
    } else if is_music_app(id) && playback == SessionPlayback::Paused {
        1
    } else if playback == SessionPlayback::Playing
        && ["msedge", "chrome", "firefox", "brave", "opera"]
            .iter()
            .any(|browser| id.to_ascii_lowercase().contains(browser))
    {
        2
    } else if current {
        3
    } else {
        4
    }
}

pub fn clean_query(query: &str) -> Result<String, &'static str> {
    let query: String = query.chars().filter(|c| !c.is_control()).collect();
    let query = query.trim();
    if query.is_empty() || query.len() > 1024 {
        return Err("media_empty_query");
    }
    Ok(query.to_string())
}
pub fn percent_encode(query: &str) -> String {
    let mut encoded = String::new();
    for b in query.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            encoded.push(char::from(b));
        } else {
            use std::fmt::Write;
            let _ = write!(encoded, "%{b:02X}");
        }
    }
    encoded
}
const PREFIXES: [&str; 5] = [
    "orpheus://search?q=",
    "https://music.163.com/#/search/m/?s=",
    "spotify:search:",
    "https://open.spotify.com/search/",
    "https://y.qq.com/n/ryqq/search?w=",
];

/// Accept exactly a constructed search URI; no user-supplied authority/path/query structure.
pub fn valid_search_uri(uri: &str) -> bool {
    if uri
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '\'' | '"'))
    {
        return false;
    }
    let Some(tail) = PREFIXES.iter().find_map(|p| uri.strip_prefix(p)) else {
        return false;
    };
    if tail.is_empty() || tail.len() > 3072 {
        return false;
    }
    let mut decoded = Vec::new();
    let mut bytes = tail.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let (Some(a), Some(b)) = (bytes.next(), bytes.next()) else {
                return false;
            };
            let (Some(a), Some(b)) = ((a as char).to_digit(16), (b as char).to_digit(16)) else {
                return false;
            };
            decoded.push((a * 16 + b) as u8);
        } else if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            decoded.push(b);
        } else {
            return false;
        }
    }
    let Ok(query) = String::from_utf8(decoded) else {
        return false;
    };
    !query.trim().is_empty()
        && !query
            .chars()
            .any(|c| c.is_control() || matches!(c, '\'' | '"'))
        && percent_encode(&query) == tail
}
pub fn search_uri(
    query: &str,
    platform: MediaPlatform,
    players: &[MediaPlayerDetection],
) -> Result<String, &'static str> {
    let encoded = percent_encode(&clean_query(query)?);
    let installed = |p| players.iter().any(|d| d.platform == p && d.installed);
    let platform = if platform == MediaPlatform::Auto {
        if installed(MediaPlatform::Netease) {
            MediaPlatform::Netease
        } else if installed(MediaPlatform::Spotify) {
            MediaPlatform::Spotify
        } else {
            MediaPlatform::QqMusic
        }
    } else {
        platform
    };
    let prefix = match platform {
        MediaPlatform::Netease if installed(platform) => PREFIXES[0],
        MediaPlatform::Netease => PREFIXES[1],
        MediaPlatform::Spotify if installed(platform) => PREFIXES[2],
        MediaPlatform::Spotify => PREFIXES[3],
        _ => PREFIXES[4],
    };
    let uri = format!("{prefix}{encoded}");
    if valid_search_uri(&uri) {
        Ok(uri)
    } else {
        Err("media_invalid_uri")
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use windows::{
        Media::Control::{
            GlobalSystemMediaTransportControlsSession as Session,
            GlobalSystemMediaTransportControlsSessionManager as Manager,
            GlobalSystemMediaTransportControlsSessionPlaybackStatus as Playback,
        },
        Win32::{
            Foundation::{ERROR_SUCCESS, HWND},
            System::{
                Registry::{
                    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY,
                    KEY_WOW64_64KEY, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
                },
                WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
            },
            UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        },
        core::{PCWSTR, w},
    };

    struct Apartment;
    impl Apartment {
        fn new() -> Result<Self, &'static str> {
            // Includes S_FALSE: every successful initialization is paired on this same thread.
            unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|_| "media_com_unavailable")?;
            Ok(Self)
        }
    }
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() }
        }
    }

    fn select_session() -> windows::core::Result<Option<Session>> {
        let manager = Manager::RequestAsync()?.join()?;
        let current_id = manager
            .GetCurrentSession()
            .ok()
            .and_then(|s| s.SourceAppUserModelId().ok());
        let sessions = manager.GetSessions()?;
        let mut ranked = Vec::new();
        for i in 0..sessions.Size()? {
            let Ok(session) = sessions.GetAt(i) else {
                continue;
            };
            let id = session.SourceAppUserModelId().unwrap_or_default();
            let playback = session
                .GetPlaybackInfo()
                .and_then(|p| p.PlaybackStatus())
                .map(|p| {
                    if p == Playback::Playing {
                        SessionPlayback::Playing
                    } else if p == Playback::Paused {
                        SessionPlayback::Paused
                    } else {
                        SessionPlayback::Other
                    }
                })
                .unwrap_or(SessionPlayback::Other);
            ranked.push((
                session_rank(
                    &id.to_string_lossy(),
                    playback,
                    current_id.as_ref() == Some(&id),
                ),
                i,
                session,
            ));
        }
        ranked.sort_by_key(|(rank, index, _)| (*rank, *index));
        Ok(ranked.into_iter().next().map(|(_, _, s)| s))
    }
    fn registered(scheme: &str) -> bool {
        let key: Vec<u16> = format!("SOFTWARE\\Classes\\{scheme}")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
                let mut handle = HKEY::default();
                if unsafe {
                    RegOpenKeyExW(
                        root,
                        PCWSTR(key.as_ptr()),
                        None,
                        KEY_READ | view,
                        &mut handle,
                    )
                } == ERROR_SUCCESS
                {
                    // An empty URL Protocol value is valid. File associations alone are not protocols.
                    let result = unsafe {
                        RegQueryValueExW(handle, w!("URL Protocol"), None, None, None, None)
                    };
                    unsafe {
                        let _ = RegCloseKey(handle);
                    }
                    if result == ERROR_SUCCESS {
                        return true;
                    }
                }
            }
        }
        false
    }
    impl MediaBackend for NativeMediaBackend {
        fn snapshot(&self) -> Result<MediaStatus, &'static str> {
            let _apartment = Apartment::new()?;
            let session = select_session().map_err(|_| "media_unavailable")?;
            let Some(session) = session else {
                return Ok(MediaStatus::default());
            };
            let properties = session
                .TryGetMediaPropertiesAsync()
                .and_then(|op| op.join())
                .ok();
            Ok(MediaStatus {
                available: true,
                playing: session
                    .GetPlaybackInfo()
                    .and_then(|p| p.PlaybackStatus())
                    .is_ok_and(|p| p == Playback::Playing),
                title: properties
                    .as_ref()
                    .and_then(|p| p.Title().ok())
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default(),
                artist: properties
                    .as_ref()
                    .and_then(|p| p.Artist().ok())
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default(),
                source_app: session
                    .SourceAppUserModelId()
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default(),
                detected_players: Vec::new(),
            })
        }
        fn control(&self, action: MediaAction) -> Result<(), &'static str> {
            let _apartment = Apartment::new()?;
            let session = select_session()
                .map_err(|_| "media_unavailable")?
                .ok_or("media_unavailable")?;
            let operation = match action {
                MediaAction::Play => session.TryPlayAsync(),
                MediaAction::Pause => session.TryPauseAsync(),
                MediaAction::TogglePlayPause => session.TryTogglePlayPauseAsync(),
                MediaAction::Next => session.TrySkipNextAsync(),
                MediaAction::Previous => session.TrySkipPreviousAsync(),
                MediaAction::NowPlaying => return Ok(()),
            };
            if operation
                .and_then(|op| op.join())
                .map_err(|_| "media_control_failed")?
            {
                Ok(())
            } else {
                Err("media_control_unsupported")
            }
        }
        fn detect_players(&self) -> Vec<MediaPlayerDetection> {
            vec![
                MediaPlayerDetection {
                    platform: MediaPlatform::Netease,
                    installed: registered("orpheus"),
                },
                MediaPlayerDetection {
                    platform: MediaPlatform::Spotify,
                    installed: registered("spotify"),
                },
                MediaPlayerDetection {
                    platform: MediaPlatform::QqMusic,
                    installed: false,
                },
            ]
        }
        fn open_uri(&self, uri: &str) -> Result<(), &'static str> {
            if !valid_search_uri(uri) {
                return Err("media_invalid_uri");
            }
            let wide: Vec<u16> = uri.encode_utf16().chain(Some(0)).collect();
            // Direct wide Win32 API: never a command interpreter or a simulated input event.
            let result = unsafe {
                ShellExecuteW(
                    Some(HWND::default()),
                    w!("open"),
                    PCWSTR(wide.as_ptr()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                )
            };
            if result.0 as isize > 32 {
                Ok(())
            } else {
                Err("media_open_failed")
            }
        }
    }
}
#[cfg(not(windows))]
impl MediaBackend for NativeMediaBackend {
    fn snapshot(&self) -> Result<MediaStatus, &'static str> {
        Ok(MediaStatus::default())
    }
    fn control(&self, _: MediaAction) -> Result<(), &'static str> {
        Err("media_unavailable")
    }
    fn detect_players(&self) -> Vec<MediaPlayerDetection> {
        Vec::new()
    }
    fn open_uri(&self, _: &str) -> Result<(), &'static str> {
        Err("media_unavailable")
    }
}

#[cfg(test)]
mod tests;
