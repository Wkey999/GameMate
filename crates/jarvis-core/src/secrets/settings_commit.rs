use super::*;

// Snapshot only the encrypted files targeted by this request. Keep the entire
// write/rollback sequence synchronous under the runtime settings write lock.
fn transaction(
    paths: Vec<PathBuf>,
    write: impl FnOnce() -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let mut originals = Vec::new();
    for path in paths {
        let previous = match fs::read(&path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(_) => return Err("credential_backup_failed"),
        };
        originals.push((path, previous));
    }
    if let Err(reason) = write() {
        let mut failed = false;
        for (path, previous) in originals.into_iter().rev() {
            let restored = match previous {
                Some(bytes) if fs::read(&path).ok().as_ref() == Some(&bytes) => true,
                Some(bytes) => replace_file(&path, &bytes).is_ok(),
                None => match fs::remove_file(&path) {
                    Ok(()) => true,
                    Err(e) => e.kind() == io::ErrorKind::NotFound,
                },
            };
            failed |= !restored;
        }
        return Err(if failed {
            "credential_rollback_failed"
        } else {
            reason
        });
    }
    Ok(())
}

pub(crate) fn commit_settings(
    current: &crate::protocol::SnapshotStatus,
    settings: &mut AdvancedSettings,
    [model, search, speech, recognition]: [Option<&str>; 4],
    speech_override: Option<&str>,
) -> Result<(), &'static str> {
    let api = &mut settings.api;
    let provider = speech_override.unwrap_or(&api.tts_provider);
    let mut paths = Vec::new();
    let backup = |_| "credential_backup_failed";
    if model.is_some() {
        paths.push(llm_provider_key_file_path(&api.base_url).map_err(backup)?);
    }
    if search.is_some() {
        paths.push(llm_provider_key_file_path(DEEPSEEK_API_URL).map_err(backup)?);
    }
    if speech.is_some() {
        if provider == "openai-tts" {
            paths.push(endpoint_key_path("tts", openai_tts_endpoint(api)).map_err(backup)?);
        } else {
            paths.push(tts_provider_key_file_path(provider).map_err(backup)?);
            if uses_legacy_tts_key(provider) {
                paths.push(tts_api_key_file_path().map_err(backup)?);
            }
        }
    }
    if recognition.is_some() {
        paths.push(endpoint_key_path("asr", &api.asr_base_url).map_err(backup)?);
    }
    transaction(paths, || {
        let api = &mut settings.api;
        let provider = speech_override.unwrap_or(&api.tts_provider);
        if let Some(key) = model {
            save_api_key_for_base_url_dpapi(&api.base_url, key)
                .map_err(|_| "model_key_write_failed")?;
        }
        if let Some(key) = search {
            save_api_key_for_base_url_dpapi(DEEPSEEK_API_URL, key)
                .map_err(|_| "search_key_write_failed")?;
        }
        if let Some(key) = speech {
            if provider == "openai-tts" {
                save_openai_tts_key(api, key)
            } else {
                save_tts_api_key_for_provider_dpapi(provider, key)
            }
            .map_err(|_| "tts_key_write_failed")?;
        }
        if let Some(key) = recognition {
            save_asr_api_key_dpapi(&api.asr_base_url, key).map_err(|_| "asr_key_write_failed")?;
        }
        if speech_override.is_some() && !has_tts_api_key_for_provider(provider) {
            return Err("bailian_key_missing");
        }
        refresh_api_key_status(api);
        if !api.api_key_configured
            && matches!(
                api.base_url.as_str(),
                SILICONFLOW_API_URL | DEEPSEEK_API_URL
            )
            && api.base_url != current.advanced_settings.api.base_url
        {
            return Err("model_provider_key_missing");
        }
        save_config(&current.audio_config, &current.persona_config, settings)
            .map_err(|_| "settings_write_failed")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn inject(fail_second: bool) {
        // Test builds use a thread-local temp config. Exercise production
        // credential writes and rollback with synthetic data only.
        let runtime = crate::JarvisRuntime::new_synthetic();
        let current = runtime
            .handle_command(crate::protocol::CoreCommand::GetSnapshotStatus)
            .await
            .unwrap();
        let mut settings = current.advanced_settings.clone();
        settings.api.base_url = SILICONFLOW_API_URL.into();
        save_api_key_for_base_url_dpapi(SILICONFLOW_API_URL, "old-fixture").unwrap();
        let first = llm_provider_key_file_path(SILICONFLOW_API_URL).unwrap();
        let second = llm_provider_key_file_path(DEEPSEEK_API_URL).unwrap();
        let previous = fs::read(&first).unwrap();
        let search = if fail_second {
            // Masked values are rejected by the second credential store.
            "********"
        } else {
            // Force a real rename failure without changing any permissions.
            fs::create_dir(config_file_path().unwrap()).unwrap();
            "search-fixture"
        };
        let result = commit_settings(
            &current,
            &mut settings,
            [Some("new-fixture"), Some(search), None, None],
            None,
        );
        assert_eq!(
            result,
            Err(if fail_second {
                "search_key_write_failed"
            } else {
                "settings_write_failed"
            })
        );
        assert_eq!(fs::read(&first).unwrap(), previous);
        assert!(!second.exists());
        fs::remove_dir_all(app_config_dir().unwrap()).unwrap();
    }
    #[tokio::test]
    async fn second_key_failure_restores_first() {
        inject(true).await;
    }
    #[tokio::test]
    async fn config_failure_restores_existing_and_removes_new() {
        inject(false).await;
    }
}
