#[cfg(not(any(target_os = "android", target_os = "ios")))]
use crate::asr::AsrEngine;
use crate::audio::{list_input_devices as enumerate_devices, AudioCapture, AudioDeviceInfo};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use crate::commands::voice_activation_commands::is_voice_activation_paused_for_recording;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use crate::shortcuts::manager::ShortcutManager;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use crate::wake_word::WakeWordService;
use std::sync::Arc;
use tauri::State;

#[tauri::command]
pub fn list_input_devices() -> Result<Vec<AudioDeviceInfo>, String> {
    enumerate_devices()
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[tauri::command]
pub fn select_input_device(
    device_names: Vec<Option<String>>,
    audio_capture: State<'_, Arc<AudioCapture>>,
    wake_word: State<'_, Arc<WakeWordService>>,
    asr_engine: State<'_, Arc<AsrEngine>>,
    shortcut_mgr: State<'_, Arc<ShortcutManager>>,
) -> Result<(), String> {
    audio_capture.set_selected_devices(device_names.clone())?;
    let busy = is_voice_activation_paused_for_recording(&asr_engine, &shortcut_mgr);
    let wake_device = device_names
        .first()
        .cloned()
        .flatten()
        .filter(|n| n != "__loopback_default__" && !n.starts_with("loopback::"));
    wake_word.reconfigure_device(wake_device, busy);
    Ok(())
}

#[cfg(any(target_os = "android", target_os = "ios"))]
#[tauri::command]
pub fn select_input_device(
    device_names: Vec<Option<String>>,
    audio_capture: State<'_, Arc<AudioCapture>>,
) -> Result<(), String> {
    audio_capture.set_selected_devices(device_names)
}

#[tauri::command]
pub fn get_audio_device_config(
    audio_capture: State<'_, Arc<AudioCapture>>,
) -> Result<Vec<Option<String>>, String> {
    Ok(audio_capture.get_selected_devices())
}
