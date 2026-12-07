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
    for json in [
        r#"{"cmd":"media_control","payload":{"action":"next"}}"#,
        r#"{"cmd":"play_external_song","payload":{"query":"晴天"}}"#,
        r#"{"cmd":"refresh_media_status"}"#,
    ] {
        let command: crate::protocol::CoreCommand = serde_json::from_str(json).unwrap();
        assert_eq!(
            serde_json::to_value(command).unwrap()["cmd"],
            serde_json::from_str::<serde_json::Value>(json).unwrap()["cmd"]
        );
    }
}
