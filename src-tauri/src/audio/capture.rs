use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::SampleFormat;
use crossbeam_channel::{bounded, Receiver, Sender};
use parking_lot::RwLock;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

use crate::asr::events::{AudioLevelPayload, AudioSourceLabel};
use crate::asr::AsrEngine;
use crate::audio::buffer::{calculate_rms_and_peak, AudioBufferStats};
use crate::audio::conditioning::{AudioConditioner, StereoSmartDownmixer};
use crate::audio::devices::get_input_device;
use crate::audio::resampler::AudioResampler;

pub const AUDIO_CHUNK_CAPACITY: usize = 2048;

/// Fixed-capacity audio block to guarantee zero heap allocation inside CPAL real-time callback.
#[derive(Clone, Copy)]
pub struct AudioBlock {
    pub data: [f32; AUDIO_CHUNK_CAPACITY],
    pub len: usize,
}

impl AudioBlock {
    #[inline(always)]
    pub fn new() -> Self {
        Self {
            data: [0.0f32; AUDIO_CHUNK_CAPACITY],
            len: 0,
        }
    }
}

#[derive(Clone, Copy)]
struct CapturedAudioBlock {
    audio: AudioBlock,
    source_id: usize,
    captured_at: Instant,
}

enum CaptureControl {
    Stop,
}

pub struct AudioCapture {
    selected_device_names: Arc<RwLock<Vec<Option<String>>>>,
    control_tx: Arc<RwLock<Option<Sender<CaptureControl>>>>,
    is_running: Arc<AtomicBool>,
    capture_handle: Arc<RwLock<Option<JoinHandle<()>>>>,
    stats: Arc<AudioBufferStats>,
}

impl AudioCapture {
    pub fn new() -> Self {
        Self {
            selected_device_names: Arc::new(RwLock::new(vec![None])),
            control_tx: Arc::new(RwLock::new(None)),
            is_running: Arc::new(AtomicBool::new(false)),
            capture_handle: Arc::new(RwLock::new(None)),
            stats: Arc::new(AudioBufferStats::new()),
        }
    }

    pub fn set_selected_devices(&self, names: Vec<Option<String>>) -> Result<(), String> {
        if names.len() > 2 {
            return Err("At most two audio input devices can be selected".to_string());
        }

        let selected = names.iter().flatten().collect::<Vec<_>>();
        if selected.len() > 1 && selected[0] == selected[1] {
            return Err("The same audio input device cannot be selected twice".to_string());
        }

        *self.selected_device_names.write() = if names.is_empty() { vec![None] } else { names };
        Ok(())
    }

    pub fn get_selected_devices(&self) -> Vec<Option<String>> {
        self.selected_device_names.read().clone()
    }

    pub fn get_selected_source_labels(&self) -> Vec<AudioSourceLabel> {
        let mut selected = self.selected_device_names.read().clone();
        if selected.is_empty() || (selected.len() == 2 && selected[1].is_none()) {
            return Vec::new();
        }
        selected.truncate(2);
        if selected.len() < 2 {
            return Vec::new();
        }

        selected
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                let name = match name.as_deref() {
                    Some("__loopback_default__") => "System Audio".to_string(),
                    Some(value) => value
                        .strip_prefix("loopback::")
                        .map(|device| format!("System Audio ({device})"))
                        .unwrap_or_else(|| value.to_string()),
                    None => "Default Microphone".to_string(),
                };
                AudioSourceLabel {
                    dialog: index + 1,
                    name,
                }
            })
            .collect()
    }

    pub fn is_capturing(&self) -> bool {
        self.is_running.load(Ordering::SeqCst)
    }

    pub fn stats(&self) -> Arc<AudioBufferStats> {
        Arc::clone(&self.stats)
    }

    pub fn start_capture(&self, app: AppHandle, asr_engine: Arc<AsrEngine>) -> Result<(), String> {
        if self.is_running.load(Ordering::SeqCst) {
            log::warn!("Audio capture is already running");
            return Ok(());
        }

        let selected_devices = self.selected_device_names.read().clone();
        let selected_devices = if selected_devices.is_empty() {
            vec![None]
        } else {
            selected_devices
        };
        let selected_devices = if selected_devices.len() == 2 && selected_devices[1].is_none() {
            vec![selected_devices[0].clone()]
        } else {
            selected_devices
        };
        let mut stream_specs = Vec::with_capacity(selected_devices.len());
        for device_name in selected_devices {
            let (device, supported_config) = get_input_device(device_name.as_deref())?;
            let sample_format = supported_config.sample_format();
            let channels = supported_config.channels() as usize;
            let sample_rate = supported_config.sample_rate().0;
            let config: cpal::StreamConfig = supported_config.into();
            log::info!(
                "Starting CPAL audio capture on device: '{}', format: {:?}, channels: {}, sample_rate: {}Hz",
                device.name().unwrap_or_else(|_| "Unknown".to_string()),
                sample_format,
                channels,
                sample_rate
            );
            stream_specs.push((device, config, sample_format, channels, sample_rate));
        }

        let (audio_tx, audio_rx) = bounded::<CapturedAudioBlock>(128);
        let (control_tx, control_rx) = bounded::<CaptureControl>(1);
        let (startup_tx, startup_rx) = bounded::<Result<(), String>>(1);
        let capture_epoch = Instant::now();

        let stats_clone = Arc::clone(&self.stats);
        let is_running_clone = Arc::clone(&self.is_running);
        let is_running_for_spawn_error = Arc::clone(&self.is_running);
        self.is_running.store(true, Ordering::SeqCst);
        *self.control_tx.write() = Some(control_tx);

        let capture_worker = thread::Builder::new()
            .name("voxlocal-audio-capture-thread".to_string())
            .spawn(move || {
                let mut streams = Vec::with_capacity(stream_specs.len());
                let mut sample_rates = Vec::with_capacity(stream_specs.len());
                for (source_id, (device, config, sample_format, channels, sample_rate)) in
                    stream_specs.into_iter().enumerate()
                {
                    let err_fn = |err| {
                        log::error!("CPAL audio stream error: {err}");
                    };
                    let stats = Arc::clone(&stats_clone);
                    let tx = audio_tx.clone();
                    let stream_res = match sample_format {
                        SampleFormat::F32 => {
                            let mut downmixer = StereoSmartDownmixer::new();
                            device.build_input_stream(
                                &config,
                                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                                    push_downmixed_f32(
                                        data,
                                        channels,
                                        source_id,
                                        sample_rate,
                                        &tx,
                                        &stats,
                                        &mut downmixer,
                                    );
                                },
                                err_fn,
                                None,
                            )
                        }
                        SampleFormat::I16 => {
                            let mut downmixer = StereoSmartDownmixer::new();
                            device.build_input_stream(
                                &config,
                                move |data: &[i16], _: &cpal::InputCallbackInfo| {
                                    push_downmixed_i16(
                                        data,
                                        channels,
                                        source_id,
                                        sample_rate,
                                        &tx,
                                        &stats,
                                        &mut downmixer,
                                    );
                                },
                                err_fn,
                                None,
                            )
                        }
                        SampleFormat::U16 => {
                            let mut downmixer = StereoSmartDownmixer::new();
                            device.build_input_stream(
                                &config,
                                move |data: &[u16], _: &cpal::InputCallbackInfo| {
                                    push_downmixed_u16(
                                        data,
                                        channels,
                                        source_id,
                                        sample_rate,
                                        &tx,
                                        &stats,
                                        &mut downmixer,
                                    );
                                },
                                err_fn,
                                None,
                            )
                        }
                        _ => {
                            let message = "Unsupported CPAL sample format".to_string();
                            log::error!("{message}");
                            let _ = startup_tx.send(Err(message));
                            is_running_clone.store(false, Ordering::SeqCst);
                            return;
                        }
                    };
                    match stream_res {
                        Ok(stream) => {
                            streams.push(stream);
                            sample_rates.push(sample_rate);
                        }
                        Err(e) => {
                            let message = format!("Failed to build input stream: {e}");
                            log::error!("{message}");
                            let _ = startup_tx.send(Err(message));
                            is_running_clone.store(false, Ordering::SeqCst);
                            return;
                        }
                    }
                }

                for stream in &streams {
                    if let Err(e) = stream.play() {
                        let message = format!("Failed to start CPAL stream: {e}");
                        log::error!("{message}");
                        let _ = startup_tx.send(Err(message));
                        is_running_clone.store(false, Ordering::SeqCst);
                        return;
                    }
                }
                let _ = startup_tx.send(Ok(()));

                let is_running_proc = Arc::clone(&is_running_clone);
                let app_proc = app.clone();
                let asr_engine_proc = Arc::clone(&asr_engine);
                let separate_inputs = sample_rates.len() > 1;
                let proc_handle = thread::spawn(move || {
                    run_capture_processing_loop(
                        app_proc,
                        asr_engine_proc,
                        audio_rx,
                        sample_rates,
                        separate_inputs,
                        capture_epoch,
                        is_running_proc,
                    );
                });

                let _ = control_rx.recv();

                for stream in &streams {
                    let _ = stream.pause();
                }
                drop(streams);

                is_running_clone.store(false, Ordering::SeqCst);
                let _ = proc_handle.join();
                log::info!("Audio capture stream stopped cleanly on capture thread.");
            })
            .map_err(|e| {
                is_running_for_spawn_error.store(false, Ordering::SeqCst);
                self.control_tx.write().take();
                format!("Failed to spawn audio capture thread: {e}")
            })?;

        match startup_rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                self.control_tx.write().take();
                let _ = capture_worker.join();
                return Err(error);
            }
            Err(_) => {
                self.control_tx.write().take();
                let _ = capture_worker.join();
                self.is_running.store(false, Ordering::SeqCst);
                return Err("Audio capture thread exited before starting streams".to_string());
            }
        }

        *self.capture_handle.write() = Some(capture_worker);
        Ok(())
    }

    pub fn stop_capture(&self) {
        if self.is_running.load(Ordering::SeqCst) {
            if let Some(tx) = self.control_tx.write().take() {
                let _ = tx.send(CaptureControl::Stop);
            }
        }

        if let Some(handle) = self.capture_handle.write().take() {
            let _ = handle.join();
        }
        self.is_running.store(false, Ordering::SeqCst);

        log::info!("CPAL audio capture stopped.");
    }
}

#[cfg(test)]
mod tests {
    use super::AudioCapture;

    #[test]
    fn accepts_two_distinct_input_devices() {
        let capture = AudioCapture::new();
        let devices = vec![
            Some("Microphone".to_string()),
            Some("loopback::Loopback".to_string()),
        ];

        assert!(capture.set_selected_devices(devices.clone()).is_ok());
        assert_eq!(capture.get_selected_devices(), devices);
        assert_eq!(
            capture.get_selected_source_labels(),
            vec![
                AudioSourceLabel {
                    dialog: 1,
                    name: "Microphone".to_string(),
                },
                AudioSourceLabel {
                    dialog: 2,
                    name: "System Audio (Loopback)".to_string(),
                },
            ]
        );
    }

    #[test]
    fn rejects_duplicate_or_excess_input_devices() {
        let capture = AudioCapture::new();
        let duplicates = vec![
            Some("Microphone".to_string()),
            Some("Microphone".to_string()),
        ];
        let too_many = vec![None, Some("One".to_string()), Some("Two".to_string())];

        assert!(capture.set_selected_devices(duplicates).is_err());
        assert!(capture.set_selected_devices(too_many).is_err());
        assert_eq!(capture.get_selected_devices(), vec![None]);
    }
}

/// Zero-allocation mono downmixing from f32 input into fixed-size stack blocks.
#[inline(always)]
fn push_downmixed_f32(
    data: &[f32],
    channels: usize,
    source_id: usize,
    sample_rate: u32,
    tx: &Sender<CapturedAudioBlock>,
    stats: &AudioBufferStats,
    downmixer: &mut StereoSmartDownmixer,
) {
    if channels == 0 {
        return;
    }

    let total_frames = data.len() / channels;
    let mut frame_idx = 0;
    let ch_f32 = channels as f32;
    let callback_at = Instant::now();

    while frame_idx < total_frames {
        let mut block = AudioBlock::new();
        let chunk_frames = (total_frames - frame_idx).min(AUDIO_CHUNK_CAPACITY);

        if channels == 1 {
            for i in 0..chunk_frames {
                block.data[i] = data[frame_idx + i].clamp(-1.0, 1.0);
            }
        } else if channels == 2 {
            for i in 0..chunk_frames {
                let start = (frame_idx + i) * 2;
                block.data[i] = downmixer.downmix_stereo_sample(data[start], data[start + 1]);
            }
        } else {
            for i in 0..chunk_frames {
                let start = (frame_idx + i) * channels;
                let frame = &data[start..start + channels];
                let sum: f32 = frame.iter().sum();
                block.data[i] = (sum / ch_f32).clamp(-1.0, 1.0);
            }
        }

        block.len = chunk_frames;
        stats.record_captured(chunk_frames);

        let later_frames = total_frames - frame_idx - chunk_frames;
        let captured_at = callback_at
            .checked_sub(Duration::from_secs_f64(
                later_frames as f64 / sample_rate as f64,
            ))
            .unwrap_or(callback_at);
        if tx
            .try_send(CapturedAudioBlock {
                audio: block,
                source_id,
                captured_at,
            })
            .is_err()
        {
            stats.record_dropped(chunk_frames);
        }

        frame_idx += chunk_frames;
    }
}

/// Zero-allocation mono downmixing from i16 input into fixed-size stack blocks.
#[inline(always)]
fn push_downmixed_i16(
    data: &[i16],
    channels: usize,
    source_id: usize,
    sample_rate: u32,
    tx: &Sender<CapturedAudioBlock>,
    stats: &AudioBufferStats,
    downmixer: &mut StereoSmartDownmixer,
) {
    if channels == 0 {
        return;
    }

    let total_frames = data.len() / channels;
    let mut frame_idx = 0;
    let scale = 1.0 / 32768.0;
    let ch_f32 = channels as f32;
    let callback_at = Instant::now();

    while frame_idx < total_frames {
        let mut block = AudioBlock::new();
        let chunk_frames = (total_frames - frame_idx).min(AUDIO_CHUNK_CAPACITY);

        if channels == 1 {
            for i in 0..chunk_frames {
                block.data[i] = (data[frame_idx + i] as f32 * scale).clamp(-1.0, 1.0);
            }
        } else if channels == 2 {
            for i in 0..chunk_frames {
                let start = (frame_idx + i) * 2;
                block.data[i] = downmixer.downmix_stereo_sample(
                    data[start] as f32 * scale,
                    data[start + 1] as f32 * scale,
                );
            }
        } else {
            for i in 0..chunk_frames {
                let start = (frame_idx + i) * channels;
                let frame = &data[start..start + channels];
                let sum: f32 = frame.iter().map(|&s| s as f32 * scale).sum();
                block.data[i] = (sum / ch_f32).clamp(-1.0, 1.0);
            }
        }

        block.len = chunk_frames;
        stats.record_captured(chunk_frames);

        let later_frames = total_frames - frame_idx - chunk_frames;
        let captured_at = callback_at
            .checked_sub(Duration::from_secs_f64(
                later_frames as f64 / sample_rate as f64,
            ))
            .unwrap_or(callback_at);
        if tx
            .try_send(CapturedAudioBlock {
                audio: block,
                source_id,
                captured_at,
            })
            .is_err()
        {
            stats.record_dropped(chunk_frames);
        }

        frame_idx += chunk_frames;
    }
}

/// Zero-allocation mono downmixing from u16 input into fixed-size stack blocks.
#[inline(always)]
fn push_downmixed_u16(
    data: &[u16],
    channels: usize,
    source_id: usize,
    sample_rate: u32,
    tx: &Sender<CapturedAudioBlock>,
    stats: &AudioBufferStats,
    downmixer: &mut StereoSmartDownmixer,
) {
    if channels == 0 {
        return;
    }

    let total_frames = data.len() / channels;
    let mut frame_idx = 0;
    let scale = 1.0 / 32768.0;
    let ch_f32 = channels as f32;
    let callback_at = Instant::now();

    while frame_idx < total_frames {
        let mut block = AudioBlock::new();
        let chunk_frames = (total_frames - frame_idx).min(AUDIO_CHUNK_CAPACITY);

        if channels == 2 {
            for i in 0..chunk_frames {
                let start = (frame_idx + i) * 2;
                block.data[i] = downmixer.downmix_stereo_sample(
                    (data[start] as f32 - 32768.0) * scale,
                    (data[start + 1] as f32 - 32768.0) * scale,
                );
            }
        } else {
            for i in 0..chunk_frames {
                let start = (frame_idx + i) * channels;
                let frame = &data[start..start + channels];
                let sum: f32 = frame.iter().map(|&s| (s as f32 - 32768.0) * scale).sum();
                block.data[i] = (sum / ch_f32).clamp(-1.0, 1.0);
            }
        }

        block.len = chunk_frames;
        stats.record_captured(chunk_frames);

        let later_frames = total_frames - frame_idx - chunk_frames;
        let captured_at = callback_at
            .checked_sub(Duration::from_secs_f64(
                later_frames as f64 / sample_rate as f64,
            ))
            .unwrap_or(callback_at);
        if tx
            .try_send(CapturedAudioBlock {
                audio: block,
                source_id,
                captured_at,
            })
            .is_err()
        {
            stats.record_dropped(chunk_frames);
        }

        frame_idx += chunk_frames;
    }
}

fn run_capture_processing_loop(
    app: AppHandle,
    asr_engine: Arc<AsrEngine>,
    rx: Receiver<CapturedAudioBlock>,
    source_sample_rates: Vec<u32>,
    separate_inputs: bool,
    capture_epoch: Instant,
    is_running: Arc<AtomicBool>,
) {
    let mut resamplers = Vec::with_capacity(source_sample_rates.len());
    for &source_rate in &source_sample_rates {
        match AudioResampler::new(source_rate, 16000) {
            Ok(resampler) => resamplers.push(resampler),
            Err(e) => {
                log::error!("Failed to initialize audio resampler: {e}");
                return;
            }
        }
    }
    let mut source_positions = vec![None; resamplers.len()];
    let mut mix_timeline: VecDeque<(f32, u8)> = VecDeque::with_capacity(8192);
    let mut next_mix_sample = 0_u64;
    let mut max_buffered_sample = 0_u64;
    let mut conditioners: Vec<_> = (0..resamplers.len())
        .map(|_| AudioConditioner::new(16_000))
        .collect();

    let mut last_level_emit = Instant::now();
    let level_emit_interval = Duration::from_millis(50);
    let mut heard_speech = false;
    let mut last_speech_at = Instant::now();
    let mut auto_stop_dispatched = false;

    while is_running.load(Ordering::Relaxed) || !rx.is_empty() {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(captured) => {
                let source_id = captured.source_id;
                let block = captured.audio;
                if block.len == 0 || source_id >= resamplers.len() {
                    continue;
                }
                if source_positions[source_id].is_none() {
                    let block_start = captured
                        .captured_at
                        .checked_sub(Duration::from_secs_f64(
                            block.len as f64 / source_sample_rates[source_id] as f64,
                        ))
                        .unwrap_or(capture_epoch);
                    source_positions[source_id] = Some(
                        (block_start
                            .saturating_duration_since(capture_epoch)
                            .as_secs_f64()
                            * 16_000.0)
                            .max(0.0) as u64,
                    );
                }
                let raw_mono_slice = &block.data[..block.len];

                match resamplers[source_id].process(raw_mono_slice) {
                    Ok(mut resampled_16k) => {
                        if !resampled_16k.is_empty() {
                            if separate_inputs {
                                process_audio(
                                    &app,
                                    &asr_engine,
                                    &mut conditioners[source_id],
                                    &resampled_16k,
                                    Some(source_id),
                                    &mut last_level_emit,
                                    level_emit_interval,
                                    &mut heard_speech,
                                    &mut last_speech_at,
                                    &mut auto_stop_dispatched,
                                );
                                continue;
                            }
                            let source_position = source_positions[source_id]
                                .as_mut()
                                .expect("source position initialized for captured block");
                            for sample in resampled_16k.drain(..) {
                                if *source_position >= next_mix_sample {
                                    accumulate_mixed_sample(
                                        &mut mix_timeline,
                                        next_mix_sample,
                                        *source_position,
                                        sample,
                                    );
                                }
                                *source_position += 1;
                            }
                            max_buffered_sample = max_buffered_sample.max(*source_position);
                        }
                    }
                    Err(e) => {
                        log::error!("Resampling error in capture worker: {e}");
                    }
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                break;
            }
        }

        let elapsed_samples = capture_epoch.elapsed().as_secs_f64() * 16_000.0;
        let safe_until = (elapsed_samples - 3_200.0).max(0.0) as u64;
        let mix_until = if is_running.load(Ordering::Relaxed) {
            safe_until
        } else {
            next_mix_sample
        };
        while next_mix_sample < mix_until {
            let mut mixed = Vec::with_capacity(640);
            while next_mix_sample < mix_until && mixed.len() < 640 {
                mixed.push(take_mixed_sample(&mut mix_timeline));
                next_mix_sample += 1;
            }

            if !mixed.is_empty() {
                process_mixed_audio(
                    &app,
                    &asr_engine,
                    &mut conditioners[0],
                    &mixed,
                    &mut last_level_emit,
                    level_emit_interval,
                    &mut heard_speech,
                    &mut last_speech_at,
                    &mut auto_stop_dispatched,
                );
            }
        }
    }

    if separate_inputs {
        for (source_id, resampler) in resamplers.iter_mut().enumerate() {
            if let Ok(flushed) = resampler.flush() {
                if !flushed.is_empty() {
                    process_audio(
                        &app,
                        &asr_engine,
                        &mut conditioners[source_id],
                        &flushed,
                        Some(source_id),
                        &mut last_level_emit,
                        level_emit_interval,
                        &mut heard_speech,
                        &mut last_speech_at,
                        &mut auto_stop_dispatched,
                    );
                }
            }
        }
    } else {
        for (source_id, resampler) in resamplers.iter_mut().enumerate() {
            if let Ok(flushed) = resampler.flush() {
                if let Some(position) = source_positions[source_id].as_mut() {
                    for sample in flushed {
                        if *position >= next_mix_sample {
                            accumulate_mixed_sample(
                                &mut mix_timeline,
                                next_mix_sample,
                                *position,
                                sample,
                            );
                        }
                        *position += 1;
                    }
                    max_buffered_sample = max_buffered_sample.max(*position);
                }
            }
        }
        while next_mix_sample < max_buffered_sample {
            let mut mixed = Vec::with_capacity(640);
            while next_mix_sample < max_buffered_sample && mixed.len() < 640 {
                mixed.push(take_mixed_sample(&mut mix_timeline));
                next_mix_sample += 1;
            }
            if !mixed.is_empty() {
                process_mixed_audio(
                    &app,
                    &asr_engine,
                    &mut conditioners[0],
                    &mixed,
                    &mut last_level_emit,
                    level_emit_interval,
                    &mut heard_speech,
                    &mut last_speech_at,
                    &mut auto_stop_dispatched,
                );
            }
        }
    }

    let _ = app.emit(
        "audio://level",
        AudioLevelPayload {
            rms: 0.0,
            peak: 0.0,
            db: -96.0,
            is_speech: false,
        },
    );
}

fn accumulate_mixed_sample(
    timeline: &mut VecDeque<(f32, u8)>,
    first_sample: u64,
    sample_index: u64,
    sample: f32,
) {
    let offset = (sample_index - first_sample) as usize;
    if offset >= timeline.len() {
        timeline.resize(offset + 1, (0.0, 0));
    }

    let entry = &mut timeline[offset];
    entry.0 += sample;
    entry.1 += 1;
}

fn take_mixed_sample(timeline: &mut VecDeque<(f32, u8)>) -> f32 {
    match timeline.pop_front() {
        Some((sum, count)) if count > 0 => (sum / count as f32).clamp(-1.0, 1.0),
        _ => 0.0,
    }
}

fn process_mixed_audio(
    app: &AppHandle,
    asr_engine: &AsrEngine,
    conditioner: &mut AudioConditioner,
    samples: &[f32],
    last_level_emit: &mut Instant,
    level_emit_interval: Duration,
    heard_speech: &mut bool,
    last_speech_at: &mut Instant,
    auto_stop_dispatched: &mut bool,
) {
    process_audio(
        app,
        asr_engine,
        conditioner,
        samples,
        None,
        last_level_emit,
        level_emit_interval,
        heard_speech,
        last_speech_at,
        auto_stop_dispatched,
    );
}

fn process_audio(
    app: &AppHandle,
    asr_engine: &AsrEngine,
    conditioner: &mut AudioConditioner,
    samples: &[f32],
    source_id: Option<usize>,
    last_level_emit: &mut Instant,
    level_emit_interval: Duration,
    heard_speech: &mut bool,
    last_speech_at: &mut Instant,
    auto_stop_dispatched: &mut bool,
) {
    let mut resampled_16k = samples.to_vec();
    conditioner.process_in_place(&mut resampled_16k);
    let (rms, peak, db) = calculate_rms_and_peak(&resampled_16k);
    let vocal_cfg = asr_engine.vocal_mode_config();
    let sensitivity_factor = 1.6 + vocal_cfg.vad_threshold.clamp(0.2, 0.8) * 3.0;
    let dynamic_speech_thresh = (conditioner.noise_floor_rms() * sensitivity_factor).max(0.003);
    let is_speech = rms > dynamic_speech_thresh || db > -48.0;

    if is_speech {
        *heard_speech = true;
        *last_speech_at = Instant::now();
    }

    if last_level_emit.elapsed() >= level_emit_interval {
        let _ = app.emit(
            "audio://level",
            AudioLevelPayload {
                rms,
                peak,
                db,
                is_speech,
            },
        );
        *last_level_emit = Instant::now();
    }

    if let Some(source_id) = source_id {
        asr_engine.feed_audio_from_source(source_id, resampled_16k);
    } else {
        asr_engine.feed_audio(resampled_16k);
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    if !*auto_stop_dispatched
        && vocal_cfg.auto_stop_on_silence
        && *heard_speech
        && asr_engine.active_origin() == Some(crate::asr::SessionOrigin::QuickDictation)
        && last_speech_at.elapsed().as_secs_f32() >= vocal_cfg.silence_timeout.clamp(1.0, 10.0)
    {
        *auto_stop_dispatched = true;
        let app_stop = app.clone();
        std::thread::spawn(move || {
            use tauri::Manager;
            if let Some(sm) =
                app_stop.try_state::<Arc<crate::shortcuts::manager::ShortcutManager>>()
            {
                sm.trigger_stop(&app_stop);
            }
        });
    }
}

#[cfg(test)]
mod mixing_tests {
    use super::{accumulate_mixed_sample, take_mixed_sample};
    use std::collections::VecDeque;

    #[test]
    fn averages_simultaneous_input_samples() {
        let mut timeline = VecDeque::new();
        accumulate_mixed_sample(&mut timeline, 0, 0, 0.4);
        accumulate_mixed_sample(&mut timeline, 0, 0, 0.8);

        assert!((take_mixed_sample(&mut timeline) - 0.6).abs() < f32::EPSILON);
    }
}
