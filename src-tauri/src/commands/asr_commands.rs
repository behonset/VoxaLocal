use crate::asr::{AsrEngine, RecognitionSettings, SessionOrigin};
use crate::audio::AudioCapture;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use crate::commands::voice_activation_commands::is_voice_activation_paused_for_recording;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use crate::shortcuts::manager::ShortcutManager;
use crate::storage::SettingsRepository;
use crate::system::gemini::{ExecutionMode, GeminiState};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use crate::wake_word::WakeWordService;
use std::sync::Arc;
use tauri::{AppHandle, State};

#[tauri::command]
pub fn get_recognition_settings(
    asr_engine: State<'_, Arc<AsrEngine>>,
) -> Result<RecognitionSettings, String> {
    Ok(asr_engine.settings())
}

#[tauri::command]
pub fn update_recognition_settings(
    settings: RecognitionSettings,
    asr_engine: State<'_, Arc<AsrEngine>>,
    settings_repo: State<'_, Arc<SettingsRepository>>,
) -> Result<RecognitionSettings, String> {
    let updated = asr_engine.update_settings(settings)?;
    if let Ok(serialized) = serde_json::to_string(&updated) {
        let _ = settings_repo.set("recognition_settings", &serialized);
    }
    Ok(updated)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[tauri::command]
pub fn start_recording(
    app: AppHandle,
    client_session_id: Option<String>,
    asr_engine: State<'_, Arc<AsrEngine>>,
    audio_capture: State<'_, Arc<AudioCapture>>,
    wake_word: State<'_, Arc<WakeWordService>>,
    shortcut_mgr: State<'_, Arc<ShortcutManager>>,
    gemini: State<'_, Arc<GeminiState>>,
) -> Result<String, String> {
    let is_online = gemini.execution_mode() == ExecutionMode::Online;

    let session_result = if is_online {
        let snapshot = gemini.settings_snapshot();
        if snapshot.api_key.trim().is_empty() {
            return Err("GEMINI_KEY_REQUIRED: Add and save a Gemini API key first.".to_string());
        }
        // Release standby wake-word stream strictly before opening active capture.
        wake_word.pause();
        asr_engine.start_online_recording(
            app.clone(),
            SessionOrigin::Studio,
            snapshot.api_key,
            snapshot.model,
            client_session_id,
            audio_capture.get_selected_source_labels(),
        )
    } else {
        let models = asr_engine.ensure_models_loaded()?;
        // Release standby wake-word stream strictly before opening active capture.
        wake_word.pause();
        asr_engine.start_recording(
            app.clone(),
            models,
            SessionOrigin::Studio,
            client_session_id,
            audio_capture.get_selected_source_labels(),
        )
    };

    let session_id = match session_result {
        Ok(sid) => sid,
        Err(e) => {
            if !is_voice_activation_paused_for_recording(&asr_engine, &shortcut_mgr) {
                wake_word.resume_if_enabled();
            }
            return Err(e);
        }
    };

    if let Err(e) = audio_capture.start_capture(app, Arc::clone(&asr_engine)) {
        let _ = asr_engine.cancel_recording(SessionOrigin::Studio);
        if !is_voice_activation_paused_for_recording(&asr_engine, &shortcut_mgr) {
            wake_word.resume_if_enabled();
        }
        return Err(format!("Failed to start microphone audio capture: {e}"));
    }

    Ok(session_id)
}

#[cfg(any(target_os = "android", target_os = "ios"))]
#[tauri::command]
pub fn start_recording(
    app: AppHandle,
    client_session_id: Option<String>,
    asr_engine: State<'_, Arc<AsrEngine>>,
    audio_capture: State<'_, Arc<AudioCapture>>,
    gemini: State<'_, Arc<GeminiState>>,
) -> Result<String, String> {
    let is_online = gemini.execution_mode() == ExecutionMode::Online;

    let session_id = if is_online {
        let snapshot = gemini.settings_snapshot();
        if snapshot.api_key.trim().is_empty() {
            return Err("GEMINI_KEY_REQUIRED: Add and save a Gemini API key first.".to_string());
        }
        asr_engine.start_online_recording(
            app.clone(),
            SessionOrigin::Studio,
            snapshot.api_key,
            snapshot.model,
            client_session_id,
            audio_capture.get_selected_source_labels(),
        )?
    } else {
        let models = asr_engine.ensure_models_loaded()?;
        asr_engine.start_recording(
            app.clone(),
            models,
            SessionOrigin::Studio,
            client_session_id,
            audio_capture.get_selected_source_labels(),
        )?
    };

    if let Err(e) = audio_capture.start_capture(app, Arc::clone(&asr_engine)) {
        let _ = asr_engine.cancel_recording(SessionOrigin::Studio);
        return Err(format!("Failed to start microphone audio capture: {e}"));
    }

    Ok(session_id)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[tauri::command]
pub fn stop_recording(
    asr_engine: State<'_, Arc<AsrEngine>>,
    audio_capture: State<'_, Arc<AudioCapture>>,
    wake_word: State<'_, Arc<WakeWordService>>,
    shortcut_mgr: State<'_, Arc<ShortcutManager>>,
) -> Result<(), String> {
    audio_capture.stop_capture();
    let res = asr_engine.stop_recording(SessionOrigin::Studio);
    if !is_voice_activation_paused_for_recording(&asr_engine, &shortcut_mgr) {
        wake_word.resume_if_enabled();
    }
    res
}

#[cfg(any(target_os = "android", target_os = "ios"))]
#[tauri::command]
pub fn stop_recording(
    asr_engine: State<'_, Arc<AsrEngine>>,
    audio_capture: State<'_, Arc<AudioCapture>>,
) -> Result<(), String> {
    audio_capture.stop_capture();
    asr_engine.stop_recording(SessionOrigin::Studio)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[tauri::command]
pub fn cancel_recording(
    asr_engine: State<'_, Arc<AsrEngine>>,
    audio_capture: State<'_, Arc<AudioCapture>>,
    wake_word: State<'_, Arc<WakeWordService>>,
    shortcut_mgr: State<'_, Arc<ShortcutManager>>,
) -> Result<(), String> {
    audio_capture.stop_capture();
    let res = asr_engine.cancel_recording(SessionOrigin::Studio);
    if !is_voice_activation_paused_for_recording(&asr_engine, &shortcut_mgr) {
        wake_word.resume_if_enabled();
    }
    res
}

#[cfg(any(target_os = "android", target_os = "ios"))]
#[tauri::command]
pub fn cancel_recording(
    asr_engine: State<'_, Arc<AsrEngine>>,
    audio_capture: State<'_, Arc<AudioCapture>>,
) -> Result<(), String> {
    audio_capture.stop_capture();
    asr_engine.cancel_recording(SessionOrigin::Studio)
}
