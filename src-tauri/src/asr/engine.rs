use crossbeam_channel::bounded;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::AppHandle;
use uuid::Uuid;

use crate::asr::events::AudioSourceLabel;
use crate::asr::model_manager::ModelManager;
use crate::asr::session::{
    spawn_online_session_worker, spawn_session_worker, ActiveSession, SessionCommand,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionOrigin {
    Studio,
    QuickDictation,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecognitionSettings {
    pub language_mode: String, // "fa", "en", "fa,en"
    pub beam_width: usize,     // 1: greedy, 4: default beam
    pub threads: usize,        // 1 to N
    pub auto_threads: bool,
}

impl Default for RecognitionSettings {
    fn default() -> Self {
        let logical_cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let default_threads = logical_cpus.clamp(1, 4);

        Self {
            language_mode: "fa".to_string(),
            beam_width: 1, // GREEDY (beam 1) matching tinyasr web demo for instantaneous real-time word typing
            threads: default_threads,
            auto_threads: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VocalModeConfig {
    #[serde(default = "default_vad_threshold")]
    pub vad_threshold: f32,
    #[serde(default = "default_silence_timeout")]
    pub silence_timeout: f32,
    #[serde(default = "default_sound_feedback")]
    pub sound_feedback: bool,
    #[serde(default)]
    pub auto_stop_on_silence: bool,
}

fn default_vad_threshold() -> f32 {
    0.5
}

fn default_silence_timeout() -> f32 {
    3.0
}

fn default_sound_feedback() -> bool {
    true
}

impl Default for VocalModeConfig {
    fn default() -> Self {
        Self {
            vad_threshold: 0.5,
            silence_timeout: 3.0,
            sound_feedback: true,
            auto_stop_on_silence: false,
        }
    }
}

impl VocalModeConfig {
    pub fn from_persisted_json(raw: &str) -> Self {
        serde_json::from_str::<VocalModeConfig>(raw).unwrap_or_default()
    }
}

pub struct AsrEngine {
    model_manager: Arc<ModelManager>,
    settings: Arc<RwLock<RecognitionSettings>>,
    vocal_mode: Arc<RwLock<VocalModeConfig>>,
    custom_dictionary: Arc<RwLock<Vec<String>>>,
    active_session: Arc<RwLock<Option<ActiveSession>>>,
}

impl AsrEngine {
    pub fn new(model_manager: Arc<ModelManager>) -> Self {
        Self {
            model_manager,
            settings: Arc::new(RwLock::new(RecognitionSettings::default())),
            vocal_mode: Arc::new(RwLock::new(VocalModeConfig::default())),
            custom_dictionary: Arc::new(RwLock::new(Vec::new())),
            active_session: Arc::new(RwLock::new(None)),
        }
    }

    pub fn settings(&self) -> RecognitionSettings {
        self.settings.read().clone()
    }

    pub fn vocal_mode_config(&self) -> VocalModeConfig {
        self.vocal_mode.read().clone()
    }

    pub fn update_vocal_mode_config(&self, cfg: VocalModeConfig) {
        *self.vocal_mode.write() = VocalModeConfig {
            vad_threshold: cfg.vad_threshold.clamp(0.2, 0.8),
            silence_timeout: cfg.silence_timeout.clamp(1.0, 10.0),
            sound_feedback: cfg.sound_feedback,
            auto_stop_on_silence: cfg.auto_stop_on_silence,
        };
    }

    pub fn custom_dictionary(&self) -> Vec<String> {
        self.custom_dictionary.read().clone()
    }

    pub fn update_custom_dictionary(&self, words: Vec<String>) {
        *self.custom_dictionary.write() = words;
    }

    pub fn update_settings(
        &self,
        new_settings: RecognitionSettings,
    ) -> Result<RecognitionSettings, String> {
        let mut s = self.settings.write();
        *s = new_settings;
        log::info!("Updated ASR recognition settings: {:?}", *s);
        Ok(s.clone())
    }

    pub fn ensure_models_loaded(&self) -> Result<Arc<tinyasr::Models>, String> {
        if let Some(models) = self.model_manager.loaded_models() {
            return Ok(models);
        }

        let threads = self.settings.read().threads;
        self.model_manager.load_models(threads)?;

        self.model_manager
            .loaded_models()
            .ok_or_else(|| "Failed to obtain loaded models reference".to_string())
    }

    pub fn is_recording(&self) -> bool {
        self.active_session.read().is_some()
    }

    pub fn is_active_session_online(&self) -> bool {
        self.active_session
            .read()
            .as_ref()
            .map(|s| s.is_online)
            .unwrap_or(false)
    }

    pub fn active_origin(&self) -> Option<SessionOrigin> {
        self.active_session.read().as_ref().map(|s| s.origin)
    }

    pub fn active_session_id(&self) -> Option<String> {
        self.active_session
            .read()
            .as_ref()
            .map(|s| s.session_id.clone())
    }

    pub fn start_recording(
        &self,
        app: AppHandle,
        models: Arc<tinyasr::Models>,
        origin: SessionOrigin,
        client_session_id: Option<String>,
        sources: Vec<AudioSourceLabel>,
    ) -> Result<String, String> {
        let mut session_guard = self.active_session.write();
        if let Some(active) = session_guard.as_ref() {
            return Err(format!(
                "RECORDING_ALREADY_ACTIVE: A recording session ({:?}, id: {}) is already active.",
                active.origin, active.session_id
            ));
        }

        let session_id = client_session_id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let (tx, rx) = bounded::<SessionCommand>(256);

        let settings = self.settings.read().clone();
        let dictionary = Arc::clone(&self.custom_dictionary);

        let handle = spawn_session_worker(
            app,
            session_id.clone(),
            models,
            settings.language_mode,
            settings.beam_width,
            dictionary,
            sources,
            rx,
        );

        let active = ActiveSession {
            session_id: session_id.clone(),
            origin,
            command_sender: tx,
            worker_handle: Some(handle),
            is_online: false,
        };

        *session_guard = Some(active);
        log::info!("Recording session started [{:?}]: {}", origin, session_id);
        Ok(session_id)
    }

    /// Starts an Online (Gemini) audio-buffering session without loading offline TinyASR models.
    pub fn start_online_recording(
        &self,
        app: AppHandle,
        origin: SessionOrigin,
        api_key: String,
        model: String,
        client_session_id: Option<String>,
        sources: Vec<AudioSourceLabel>,
    ) -> Result<String, String> {
        let mut session_guard = self.active_session.write();
        if let Some(active) = session_guard.as_ref() {
            return Err(format!(
                "RECORDING_ALREADY_ACTIVE: A recording session ({:?}, id: {}) is already active.",
                active.origin, active.session_id
            ));
        }

        let session_id = client_session_id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let (tx, rx) = bounded::<SessionCommand>(256);
        let settings = self.settings.read().clone();
        let dictionary = Arc::clone(&self.custom_dictionary);

        let handle = spawn_online_session_worker(
            app,
            session_id.clone(),
            origin,
            api_key,
            model,
            settings.language_mode,
            dictionary,
            sources,
            rx,
        );

        let active = ActiveSession {
            session_id: session_id.clone(),
            origin,
            command_sender: tx,
            worker_handle: Some(handle),
            is_online: true,
        };

        *session_guard = Some(active);
        log::info!(
            "Online Gemini recording session started [{:?}]: {}",
            origin,
            session_id
        );
        Ok(session_id)
    }

    pub fn feed_audio(&self, pcm_chunk: Vec<f32>) {
        if let Some(active) = self.active_session.read().as_ref() {
            if let Err(e) = active
                .command_sender
                .try_send(SessionCommand::Audio(pcm_chunk))
            {
                log::warn!("Audio queue full or dropped: {e}");
            }
        }
    }

    pub fn feed_audio_from_source(&self, source_id: usize, pcm_chunk: Vec<f32>) {
        if let Some(active) = self.active_session.read().as_ref() {
            if let Err(e) = active
                .command_sender
                .try_send(SessionCommand::AudioFrom(source_id, pcm_chunk))
            {
                log::warn!("Source audio queue full or dropped: {e}");
            }
        }
    }

    pub fn stop_recording(&self, origin: SessionOrigin) -> Result<(), String> {
        let mut session_guard = self.active_session.write();
        if let Some(active) = session_guard.as_ref() {
            if active.origin != origin {
                return Err(format!(
                    "Cannot stop recording: active session belongs to {:?}, requested by {:?}",
                    active.origin, origin
                ));
            }
        }

        if let Some(mut active) = session_guard.take() {
            let _ = active.command_sender.send(SessionCommand::Finish);
            if !active.is_online {
                // Offline TinyASR finalizes in milliseconds; join synchronously.
                if let Some(handle) = active.worker_handle.take() {
                    let _ = handle.join();
                }
            } else {
                // Online Gemini worker runs HTTPS in the background and emits finalized events when ready.
                drop(active.worker_handle.take());
            }
            log::info!(
                "Recording session stopped [{:?}, online={}]: {}",
                origin,
                active.is_online,
                active.session_id
            );
            Ok(())
        } else {
            Ok(())
        }
    }

    pub fn cancel_recording(&self, origin: SessionOrigin) -> Result<(), String> {
        let mut session_guard = self.active_session.write();
        if let Some(active) = session_guard.as_ref() {
            if active.origin != origin {
                return Err(format!(
                    "Cannot cancel recording: active session belongs to {:?}, requested by {:?}",
                    active.origin, origin
                ));
            }
        }

        if let Some(mut active) = session_guard.take() {
            let _ = active.command_sender.send(SessionCommand::Cancel);
            if let Some(handle) = active.worker_handle.take() {
                let _ = handle.join();
            }
            log::info!(
                "Recording session cancelled [{:?}]: {}",
                origin,
                active.session_id
            );
            Ok(())
        } else {
            Ok(())
        }
    }

    pub fn force_cancel(&self) -> Result<(), String> {
        let mut session_guard = self.active_session.write();
        if let Some(mut active) = session_guard.take() {
            let _ = active.command_sender.send(SessionCommand::Cancel);
            if let Some(handle) = active.worker_handle.take() {
                let _ = handle.join();
            }
            log::info!("Recording session force-cancelled: {}", active.session_id);
        }
        Ok(())
    }
}
