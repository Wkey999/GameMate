use super::*;

#[test]
fn music_aumids_and_session_sort_put_music_ahead_of_browser() {
    use SessionPlayback::{Other, Paused, Playing};
    for id in [
        "QQMusic.exe",
        "Tencent.QQMusic_1.2.3_x64__abc!App",
        "TencentTechnology.Music_xyz!App",
        "cloudmusic.exe",
        "NeteaseCloudMusic_1.0!App",
        "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
        "KuGou.exe",
        "KwMusic.exe",
        "AppleInc.AppleMusic_nzyj5cx40ttqa!App",
        "foobar2000.exe",
    ] {
        assert!(is_music_app(id), "{id}");
        assert_eq!(session_rank(id, Playing, false), 0);
        assert_eq!(session_rank(id, Paused, false), 1);
        assert_eq!(session_rank(id, Other, false), 4);
    }
    let mut sessions = [
        ("unknown", Other, false),
        ("msedge.exe", Playing, true),
        ("Spotify.exe", Paused, false),
        ("QQMusic.exe", Playing, false),
        ("current", Other, true),
        ("chrome.exe", Paused, false),
    ];
    sessions.sort_by_key(|(id, playing, current)| session_rank(id, *playing, *current));
    assert_eq!(
        sessions.map(|s| s.0),
        [
            "QQMusic.exe",
            "Spotify.exe",
            "msedge.exe",
            "current",
            "unknown",
            "chrome.exe"
        ]
    );
    for id in [
        "msedge.exe",
        "chrome.exe",
        "eldenring.exe",
        "MusicPlayer",
        "Tencent.Game",
    ] {
        assert!(!is_music_app(id));
    }
}

#[test]
fn uri_utf8_rfc3986_and_sanitization() {
    assert_eq!(clean_query(" \n晴\0天\r ").unwrap(), "晴天");
    assert!(clean_query("\0\n \t").is_err());
    assert_eq!(
        percent_encode("晴天 A&B/\"?+#%"),
        "%E6%99%B4%E5%A4%A9%20A%26B%2F%22%3F%2B%23%25"
    );
    assert_eq!(percent_encode("AZaz09-._~"), "AZaz09-._~");
    for platform in [
        MediaPlatform::Auto,
        MediaPlatform::Netease,
        MediaPlatform::Spotify,
        MediaPlatform::QqMusic,
    ] {
        let uri = search_uri("周杰伦 晴天 & /?@#%", platform, &[]).unwrap();
        assert!(valid_search_uri(&uri), "{uri}");
    }
}
#[test]
fn uri_whitelist_rejects_authorities_schemes_quotes_and_noncanonical_data() {
    for uri in [
        "",
        "cmd:calc",
        "file:///C:/test",
        "javascript:alert(1)",
        "qqmusic://qq.com/ui/search?w=a",
        "spotify://search/a",
        "https://open.spotify.com.evil/search/a",
        "https://evil@open.spotify.com/search/a",
        "https://open.spotify.com@evil/search/a",
        "https://open.spotify.com:443/search/a",
        "https://open.spotify.com/search//evil",
        "https://open.spotify.com/search/a?b=c",
        "https://open.spotify.com/search/a#b",
        "https://open.spotify.com/search/a\\b",
        "https://open.spotify.com/search/a b",
        "https://open.spotify.com/search/\"a\"",
        "https://open.spotify.com/search/'a'",
        "spotify:search:a\n",
        "spotify:search:",
        "spotify:search:%",
        "spotify:search:%FF",
        "spotify:search:%00",
        "spotify:search:%0A",
        "spotify:search:%22a%22",
        "spotify:search:%27a%27",
        "spotify:search:%20",
        "spotify:search:%61",
        "spotify:search:%e6%99%b4",
        "orpheus://search.evil?q=a",
        "orpheus://evil@search?q=a",
        "https://music.163.com/#/song?s=a",
    ] {
        assert!(!valid_search_uri(uri), "accepted {uri:?}");
    }
    for prefix in PREFIXES {
        assert!(valid_search_uri(&format!("{prefix}%E6%99%B4%E5%A4%A9")));
    }
}

fn players(netease: bool, spotify: bool) -> Vec<MediaPlayerDetection> {
    vec![
        MediaPlayerDetection {
            platform: MediaPlatform::Netease,
            installed: netease,
        },
        MediaPlayerDetection {
            platform: MediaPlatform::Spotify,
            installed: spotify,
        },
    ]
}
#[test]
fn search_platform_fallback_uses_only_registered_protocols() {
    for (n, s, prefix) in [
        (true, true, PREFIXES[0]),
        (true, false, PREFIXES[0]),
        (false, true, PREFIXES[2]),
        (false, false, PREFIXES[4]),
    ] {
        assert_eq!(
            search_uri("Numb", MediaPlatform::Auto, &players(n, s)).unwrap(),
            format!("{prefix}Numb")
        );
    }
    for (platform, registered, web) in [
        (MediaPlatform::Netease, PREFIXES[0], PREFIXES[1]),
        (MediaPlatform::Spotify, PREFIXES[2], PREFIXES[3]),
    ] {
        assert_eq!(
            search_uri("a", platform, &players(true, true)).unwrap(),
            format!("{registered}a")
        );
        assert_eq!(search_uri("a", platform, &[]).unwrap(), format!("{web}a"));
    }
    assert_eq!(
        search_uri("a", MediaPlatform::QqMusic, &players(true, true)).unwrap(),
        format!("{}a", PREFIXES[4])
    );
    assert_eq!(
        search_uri("a", MediaPlatform::LxMusic, &players(true, true)).unwrap(),
        format!("{}a", PREFIXES[5])
    );
    assert_eq!(
        serde_json::from_str::<MediaPlatform>(r#""lx_music""#).unwrap(),
        MediaPlatform::LxMusic
    );
    assert!(valid_media_uri("lxmusic://music/search?keywords=Numb"));
}
#[test]
fn old_config_media_defaults_and_protocol_roundtrips() {
    let mut json = serde_json::to_value(crate::protocol::AdvancedSettings::default()).unwrap();
    json.as_object_mut().unwrap().remove("media_control");
    let settings: crate::protocol::AdvancedSettings = serde_json::from_value(json).unwrap();
    assert_eq!(settings.media_control, MediaControlConfig::default());
    assert_eq!(
        serde_json::from_str::<MediaControlConfig>("{}").unwrap(),
        MediaControlConfig::default()
    );
    let partial: MediaControlConfig = serde_json::from_str(r#"{"enabled":false}"#).unwrap();
    assert!(!partial.enabled && !partial.allow_deeplink_in_game);
    assert!(!partial.musicdl_bridge_enabled && !partial.musicdl_auto_play);
    assert!(
        !serde_json::from_str::<MediaStatus>("{}")
            .unwrap()
            .musicdl_installed
    );
    for json in [
        r#"{"cmd":"media_control","payload":{"action":"next"}}"#,
        r#"{"cmd":"play_external_song","payload":{"query":"晴天"}}"#,
        r#"{"cmd":"refresh_media_status"}"#,
        r#"{"cmd":"launch_musicdl_download","payload":{"query":"晴天"}}"#,
        r#"{"cmd":"sync_downloaded_songs"}"#,
        r#"{"cmd":"open_recommended_plugin_url","payload":{"plugin_id":"musicdl"}}"#,
    ] {
        let command: crate::protocol::CoreCommand = serde_json::from_str(json).unwrap();
        assert_eq!(
            serde_json::to_value(command).unwrap()["cmd"],
            serde_json::from_str::<serde_json::Value>(json).unwrap()["cmd"]
        );
    }
}

#[test]
fn media_song_id_and_closed_link_validation() {
    for id in ["1", "0001", "12345678901234567890"] {
        assert!(valid_song_id(id));
    }
    for id in [
        "",
        "123456789012345678901",
        "１２３",
        "-1",
        "1/",
        "1?x",
        "1\n",
        "1.0",
        "1e3",
    ] {
        assert!(!valid_song_id(id));
    }
    for raw in [
        r#"{"result":{"songs":[{"id":123}]}}"#,
        r#"{"result":{"songs":[{"id":"123"}]}}"#,
    ] {
        assert_eq!(parse_netease_song_id(raw).as_deref(), Some("123"));
    }
    for raw in [
        "invalid",
        "{}",
        r#"{"result":{"songs":[]}}"#,
        r#"{"result":{"songs":[{"id":-1}]}}"#,
        r#"{"result":{"songs":[{"id":1.5}]}}"#,
        r#"{"result":{"songs":[{"id":"x"},{"id":123}]}}"#,
    ] {
        assert!(parse_netease_song_id(raw).is_none());
    }
    for uri in ["orpheus://song/123/?autoplay=1", "spotify:track:Ab09"] {
        assert!(valid_media_uri(uri));
    }
    for (_, uri) in RECOMMENDED_PLUGINS {
        assert!(valid_media_uri(uri));
        assert!(!valid_search_uri(uri));
    }
    for uri in [
        "orpheus://song/1/?autoplay=0",
        "orpheus://song/1/?autoplay=1&x=y",
        "orpheus://song/１２/?autoplay=1",
        "spotify:track:",
        "spotify:track:a/b",
        "spotify:track:a?x=y",
        "https://github.com/CharlesPikachu/musicdl/",
        "https://github.com/CharlesPikachu/musicdl?x=1",
        "https://evil.com/",
        "https://charlespikachu.github.io/musicsquare",
    ] {
        assert!(!valid_media_uri(uri), "{uri}");
    }
    assert!(!valid_media_uri(&format!(
        "spotify:track:{}",
        "a".repeat(41)
    )));
    assert!(recommended_plugin_url("https://github.com/CharlesPikachu/musicdl").is_none());
    assert!(recommended_plugin_url("Musicdl").is_none());
}

#[test]
fn media_musicdl_path_is_existence_only_and_argv_cannot_add_options() {
    let dir = std::env::temp_dir().join(format!(
        "gamemate-media-path-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    // These invalid binaries are never executed, including for version detection.
    std::fs::write(dir.join("musicdl.cmd"), b"should never run").unwrap();
    assert!(musicdl_from_path(&std::env::join_paths([&dir]).unwrap()).is_none());
    std::fs::write(dir.join("musicdl.exe"), b"not an executable").unwrap();
    assert_eq!(
        musicdl_from_path(&std::env::join_paths([Path::new("."), &dir]).unwrap()),
        Some(dir.join("musicdl.exe"))
    );
    assert!(musicdl_from_path(std::ffi::OsStr::new(".")).is_none());
    let query = "晴天 & calc.exe; $(whoami) \" --help";
    let invocation = musicdl_invocation(&dir.join("musicdl.exe"), query).unwrap();
    assert_eq!(invocation.args, ["-k", query]);
    for query in ["", "  --help", "-k x", "\n-\0x"] {
        assert!(clean_download_query(query).is_err());
    }
    assert!(clean_download_query(&"晴".repeat(120)).is_ok());
    assert!(clean_download_query(&"晴".repeat(121)).is_err());
    assert!(musicdl_invocation(Path::new("musicdl.exe"), "晴天").is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
