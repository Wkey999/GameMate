//! 播报配置的乐观锁补丁与原子落盘。
use crate::protocol::AnnouncerConfig;
use std::path::Path;

pub const MIN_WEBHOOK_TOKEN_CHARS: usize = 16;

const PATCHABLE_FIELDS: &[&str] = &[
    "enabled",
    "desktop_mode_enabled",
    "verbosity",
    "quiet_until",
    "use_fast_model",
    "idle_defer_enabled",
    "idle_pause_secs",
    "approval_reminder_enabled",
    "approval_reminder_secs",
    "cooldown_secs",
    "merge_window_secs",
    "event_ttl_secs",
    "webhook_enabled",
    "webhook_port",
    "webhook_token",
    "cli_sources",
    "win_notify_enabled",
    "win_notify_apps",
];

/// 校验 Webhook 令牌最小强度（16–128 非空白可见字符）。
pub fn is_valid_webhook_token(token: &str) -> bool {
    let t = token.trim();
    let len = t.chars().count();
    (MIN_WEBHOOK_TOKEN_CHARS..=128).contains(&len)
        && t.chars().all(|c| !c.is_whitespace() && !c.is_control())
}

/// 应用局部补丁：只接受白名单字段；`revision`/`version` 由服务端维护。
/// - 未传 `webhook_token` 或传入空串时保留原已存 token，仅在显式传入非空新 token 时覆盖并校验强度；
/// - 成功后 revision 自增 1；校验失败不改动任何字段。
pub fn apply_patch(
    current: &AnnouncerConfig,
    patch: &serde_json::Value,
) -> Result<AnnouncerConfig, &'static str> {
    let Some(map) = patch.as_object() else {
        return Err("announcer_invalid_patch");
    };
    if map.is_empty() {
        return Err("announcer_invalid_patch");
    }
    let mut merged = serde_json::to_value(current).map_err(|_| "announcer_invalid_patch")?;
    let Some(root) = merged.as_object_mut() else {
        return Err("announcer_invalid_patch");
    };
    for (key, value) in map {
        if !PATCHABLE_FIELDS.contains(&key.as_str()) {
            return Err("announcer_unknown_field");
        }
        if key == "webhook_token" {
            let Some(raw) = value.as_str() else {
                return Err("announcer_invalid_token");
            };
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                // 传空串视为不改动已存凭据，避免前端空值回传抹掉原 token。
                continue;
            }
            if !is_valid_webhook_token(trimmed) {
                return Err("announcer_invalid_token");
            }
            root.insert(key.clone(), serde_json::Value::String(trimmed.to_string()));
            continue;
        }
        root.insert(key.clone(), value.clone());
    }
    let mut next: AnnouncerConfig =
        serde_json::from_value(merged).map_err(|_| "announcer_invalid_config")?;
    // 已学到的 AUMID 属于运行时事实，前端整表提交时不能把它冲掉。
    for app in &mut next.win_notify_apps {
        if app.learned_aumid.is_none()
            && let Some(prev) = current
                .win_notify_apps
                .iter()
                .find(|p| p.app_id == app.app_id)
        {
            app.learned_aumid = prev.learned_aumid.clone();
        }
    }
    next.version = current.version;
    next.ensure_default_cli_sources();
    next.validate()?;
    next.revision = current.revision.saturating_add(1);
    Ok(next)
}

/// 读取独立的播报配置 JSON（测试与独立 overlay 用）；坏文件/缺失回落到默认值。
pub fn load_from_file(path: &Path) -> AnnouncerConfig {
    let mut cfg = std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<AnnouncerConfig>(&raw).ok())
        .filter(|cfg| cfg.validate().is_ok())
        .unwrap_or_default();
    cfg.ensure_default_sources();
    cfg
}

/// 原子写入独立播报配置 JSON。
pub fn save_to_file(path: &Path, cfg: &AnnouncerConfig) -> Result<(), String> {
    let json = serde_json::to_string_pretty(cfg).map_err(|e| format!("serialize announcer failed: {e}"))?;
    crate::secrets::replace_file(path, json.as_bytes()).map_err(|e| format!("write announcer config failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{AnnouncerVerbosity, WinNotifySourceMode};

    #[test]
    fn patch_increments_revision_and_rejects_unknown_fields() {
        let current = AnnouncerConfig::default();
        let next = apply_patch(
            &current,
            &serde_json::json!({"enabled": true, "verbosity": "brief", "cooldown_secs": 10}),
        )
        .unwrap();
        assert!(next.enabled);
        assert_eq!(next.verbosity, AnnouncerVerbosity::Brief);
        assert_eq!(next.cooldown_secs, 10);
        assert_eq!(next.revision, current.revision + 1);

        assert_eq!(
            apply_patch(&current, &serde_json::json!({"revision": 99})),
            Err("announcer_unknown_field")
        );
        assert_eq!(
            apply_patch(&current, &serde_json::json!({"webhook_port": 0})),
            Err("announcer_invalid_port")
        );
        assert_eq!(
            apply_patch(&current, &serde_json::json!({"verbosity": "loud"})),
            Err("announcer_invalid_config")
        );
        assert_eq!(apply_patch(&current, &serde_json::json!("x")), Err("announcer_invalid_patch"));
    }

    #[test]
    fn patch_preserves_existing_webhook_token_on_empty_and_enforces_min_strength() {
        let mut current = AnnouncerConfig::default();
        current.webhook_token = "existing-strong-token-012345".into();
        // 省略或传空串均保留旧 token。
        let kept1 = apply_patch(&current, &serde_json::json!({"cooldown_secs": 15})).unwrap();
        assert_eq!(kept1.webhook_token, "existing-strong-token-012345");
        let kept2 = apply_patch(&current, &serde_json::json!({"webhook_token": "   ", "cooldown_secs": 12})).unwrap();
        assert_eq!(kept2.webhook_token, "existing-strong-token-012345");
        // 弱令牌拒绝。
        assert_eq!(
            apply_patch(&current, &serde_json::json!({"webhook_token": "short"})),
            Err("announcer_invalid_token")
        );
        assert_eq!(
            apply_patch(&current, &serde_json::json!({"webhook_token": "has space 0123456789"})),
            Err("announcer_invalid_token")
        );
        // 合法新强令牌更新成功。
        let updated = apply_patch(
            &current,
            &serde_json::json!({"webhook_token": "new-strong-token-987654321"}),
        )
        .unwrap();
        assert_eq!(updated.webhook_token, "new-strong-token-987654321");
    }

    #[test]
    fn patch_preserves_learned_aumid_and_im_defaults_stay_safe() {
        let mut current = AnnouncerConfig::default();
        current.win_notify_apps[0].learned_aumid = Some("Weixin.Real".into());
        let patch = serde_json::to_value(&current.win_notify_apps).unwrap();
        let next = apply_patch(&current, &serde_json::json!({"win_notify_apps": patch})).unwrap();
        assert_eq!(next.win_notify_apps[0].learned_aumid.as_deref(), Some("Weixin.Real"));
        // 旧档缺字段也能加载（全字段默认），且旧档缺 workbuddy/workbuddy_ai 与新桌面应用预设时自动补齐且保留用户已有项。
        let mut legacy: AnnouncerConfig = serde_json::from_str(
            r#"{"cli_sources":[{"cli_id":"codebuddy","enabled":false},{"cli_id":"codex","enabled":true}],"win_notify_apps":[{"app_id":"Weixin","display_name":"微信","enabled":false,"mode":"source_count_only","allow_cloud_summary":false,"allow_cloud_tts":false,"aumid_candidates":["Weixin"]}]}"#,
        )
        .unwrap();
        legacy.ensure_default_sources();
        assert!(!legacy.cli_enabled("codebuddy"), "旧档用户已关闭项不得被覆盖");
        assert!(legacy.cli_enabled("workbuddy"), "旧档缺项应自动补齐 workbuddy");
        assert!(legacy.cli_enabled("workbuddy_ai"), "旧档缺项应自动补齐 workbuddy_ai");
        let legacy_weixin = legacy.win_notify_apps.iter().find(|a| a.app_id == "Weixin").unwrap();
        assert!(!legacy_weixin.enabled, "旧档用户已关闭的微信开关不得被覆盖");
        assert!(!legacy_weixin.allow_cloud_tts, "旧档用户显式关闭的云音色不得被覆盖");
        assert_eq!(legacy.win_notify_apps.len(), 10, "旧档应自动补齐 10 个常用桌面应用预设");
        for expected_id in [
            "Weixin",
            "MSTeams_8wekyb3d8bbwe!MSTeams",
            "QQ",
            "Feishu",
            "DingTalk",
            "WorkBuddy.WorkBuddy",
            "WorkBuddy.WorkBuddyAI",
            "OpenAI.Codex_2p2nqsd0c76g0!App",
            "com.stablyai.orca",
            "Facebook.Muse_8xx8rvfyw5nnt!App",
        ] {
            assert!(
                legacy.win_notify_apps.iter().any(|a| a.app_id == expected_id),
                "缺少预设应用 {expected_id}"
            );
        }

        // 默认分层隐私 + 默认统一用当前搭档音色（allow_cloud_tts = true）。
        let fresh = AnnouncerConfig::default();
        let weixin = fresh.win_notify_apps.iter().find(|a| a.app_id == "Weixin").unwrap();
        assert_eq!(weixin.mode, WinNotifySourceMode::SourceCountOnly);
        assert!(!weixin.allow_cloud_summary);
        assert!(weixin.allow_cloud_tts, "IM 默认沿用当前搭档音色播报");
        assert!(
            weixin.matches_aumid(r"D:\program\Weixin\Weixin.exe"),
            "微信预设必须匹配本机可执行路径尾段"
        );
        assert!(weixin.matches_aumid("Weixin"));
        assert!(!weixin.matches_aumid(r"D:\program\NotWeixin\Other.exe"));
        let wb = fresh
            .win_notify_apps
            .iter()
            .find(|a| a.app_id == "WorkBuddy.WorkBuddy")
            .unwrap();
        assert_eq!(wb.mode, WinNotifySourceMode::SummaryWithBody);
        assert!(wb.allow_cloud_summary);
        assert!(wb.allow_cloud_tts);
    }

    #[test]
    fn file_roundtrip_is_atomic_and_bad_file_falls_back() {
        let dir = std::env::temp_dir().join(format!("gamemate-announcer-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("announcer.json");
        let mut cfg = AnnouncerConfig::default();
        cfg.revision = 7;
        cfg.enabled = true;
        save_to_file(&path, &cfg).unwrap();
        assert_eq!(load_from_file(&path), cfg);
        std::fs::write(&path, "{ broken").unwrap();
        assert_eq!(load_from_file(&path), AnnouncerConfig::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
