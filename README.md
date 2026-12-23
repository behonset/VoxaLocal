# VoxaLocal — Offline Persian & English Speech Recognition Studio

<p align="center">
  <img src="public/icon.png" width="128" height="128" alt="VoxaLocal Logo" />
</p>

<p align="center">
  <strong>Native, 100% Offline Persian & English Speech Recognition Studio with Global Desktop Dictation Modal (Push-to-Talk)</strong><br>
  <em>High-performance, privacy-first, zero-latency desktop speech-to-text studio powered by native TinyASR int4 Zipformer2 transducers and Silero VAD.</em>
</p>

<p align="center">
  <a href="https://github.com/amirrezamortazavifard/VoxaLocal/releases"><img src="https://img.shields.io/github/v/release/amirrezamortazavifard/VoxaLocal?color=06b6d4&style=flat-square" alt="GitHub Release"></a>
  <img src="https://img.shields.io/badge/Version-v2.0.3-cyan?style=flat-square" alt="Version 2.0.3">
  <img src="https://img.shields.io/badge/Privacy-100%25%20Offline-emerald?style=flat-square" alt="100% Offline">
  <img src="https://img.shields.io/badge/Platform-Windows%20%7C%20macOS%20%7C%20Linux-blue?style=flat-square" alt="Platforms">
  <img src="https://img.shields.io/badge/Tauri-2.0-indigo?style=flat-square" alt="Tauri 2.0">
  <img src="https://img.shields.io/badge/Rust-2021-orange?style=flat-square" alt="Rust 2021">
  <img src="https://img.shields.io/badge/Engine-TinyASR%20int4-purple?style=flat-square" alt="TinyASR">
  <img src="https://img.shields.io/badge/VAD-Silero%20v5-teal?style=flat-square" alt="Silero VAD">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-rose?style=flat-square" alt="License"></a>
</p>

<p align="center">
  <img src="public/banner.jpg" alt="VoxaLocal — Offline Speech Recognition Studio Banner" width="100%" />
</p>

---

## 🌟 Overview

**VoxaLocal** is a production-grade, 100% offline desktop speech recognition application designed specifically for **Persian (`fa`)** and **English (`en`)**. It implements the speech recognition pipeline pioneered by Telegram's **TinyASR** engine, running quantized Zipformer2 transducer neural networks entirely locally on your CPU with SIMD acceleration.

### 🧠 Zero-Setup Bundled AI Models
All VoxaLocal installer packages come **pre-packaged with verified Persian & English Zipformer2 models and Silero VAD**. When you install and launch VoxaLocal, it automatically unpacks and loads the AI models into memory on first boot — **no manual downloads, external servers, or complicated setup required!**

---

## 🚀 Key Features

- **🎙️ Global Desktop Dictation Modal (Push-to-Talk / Toggle)**:
  Trigger speech recognition from any application across your entire desktop with a configurable global hotkey (`Ctrl + Shift + B`). A sleek, non-activating floating modal appears at the bottom-center of your screen, streaming words in real-time as you speak.
- **⚡ Telegram-Style Live Word-by-Word Streaming**:
  Visual re-decoding distinguishes intermediate acoustic hypotheses (`tail`), full-context re-decoding corrections (`open` with subtle glow highlights), and finalized words (`commit`).
- **📁 Advanced Audio File Transcription**:
  Transcribe audio recordings in **OGG (Opus Telegram voice messages)**, **MP3**, **WAV**, **FLAC**, and **M4A**. Features a Telegram-style variable-height waveform timeline, real-time word streaming, and progress tracking.
- **✏️ In-Modal Live Text Editing & Copy**:
  Instantly edit, review, or copy transcribed text directly from the quick dictation modal before sending or saving.
- **🛡️ 100% Offline & Private**:
  Zero cloud telemetry, zero API keys, and zero network dependency. Your voice never leaves your physical machine.
- **🇮🇷 Persian Typography Normalizer**:
  Smart Persian character unification and zero-width non-joiner (`ZWNJ` / half-space) handling for grammatically accurate transcripts.
- **🗄️ Local SQLite History & Subtitle Export**:
  Save transcripts to a local SQLite database and export in standard subtitle formats (**SRT**), Plain Text (**TXT**), or timestamped **JSON**.
- **💻 Responsive & Collapsible Dashboard**:
  Features a collapsible sidebar and responsive layout designed to fit cleanly on compact desktop screens.

---

## 📦 Download & Installation

Download the official installer for your operating system from [GitHub Releases](https://github.com/amirrezamortazavifard/VoxaLocal/releases):

### Windows
- **Standard Installer**: `VoxaLocal_2.0.2_x64-setup.exe` (NSIS setup with start menu shortcuts)
- **Enterprise Installer**: `VoxaLocal_2.0.2_x64_en-US.msi` (WiX package for automated deployment)

### macOS (Universal)
- **Disk Image**: `VoxaLocal_2.0.2_universal.dmg` (Universal binary supporting Apple Silicon M1/M2/M3/M4 & Intel x86_64)

### Linux
- **Standalone Portable**: `VoxaLocal_2.0.2_amd64.AppImage` (Run directly without installation)
- **Debian / Ubuntu**: `voxalocal_2.0.2_amd64.deb` (`sudo dpkg -i voxalocal_2.0.2_amd64.deb`)

---

## 🏗️ Architecture & Pipeline

```mermaid
flowchart TD
    subgraph Audio_Layer [Audio Capture & DSP]
        MIC[Microphone / CPAL] -->|AudioBlock 2048 f32| MIX[Mono Downmix on Stack]
        MIX -->|44.1k / 48k| RES[Rubato 0.16 Resampler]
        RES -->|16 kHz Mono Float32| RING[Bounded Audio Channel]
    end

    subgraph ASR_Layer [Native Rust ASR Engine]
        RING --> SESS[TinyASR Session Worker]
        MODELS[(Bundled Zipformer2 & Silero VAD)] -.-> SESS
        SESS -->|Streaming Pass| STREAM[Frame Hypothesis]
        SESS -->|Silence / EOU| REDEC[Full-Context Re-decode]
        STREAM --> DISPATCH[Event Dispatcher]
        REDEC --> DISPATCH
    end

    subgraph UI_Layer [Tauri 2.0 Webview]
        DISPATCH -->|asr://partial| MODAL[Floating Dictation Modal]
        DISPATCH -->|asr://commit| MODAL
        DISPATCH --> STUDIO[Studio Dashboard]
        MODAL -->|Instant Copy / Edit| USER[User Output]
        STUDIO -->|Save Record| DB[(SQLite Database)]
    end
```

---

## 🧠 Speech Models & Optional Google Gemini AI

### Multi-Model Native TinyASR Support
- **Default (`en-fa.tzf`)**: Bundled Persian & English Zipformer2 model.
- **Shenava Rizeh v1.6 (`shenava-rizeh-v1.6.tzf`)**: Hosted in `models/shenava-rizeh-v1.6.tzf` in the project GitHub repository (originating from [Reza2kn/Shenava-Rizeh-v1.6](https://huggingface.co/Reza2kn/Shenava-Rizeh-v1.6)) and downloadable directly via the **Model Manager** hub. Coexists with `en-fa.tzf`, shares `silero_vad.onnx`, and runs 100% offline through the native Rust TinyASR engine.

### Optional Online Mode (Google Gemini API)
VoxaLocal is **offline-first**: in **Offline** mode, zero network calls are made and no API key is required. When you explicitly provide a Google AI Studio API key (`x-goog-api-key`) and switch to **Online** mode, VoxaLocal supports:
- **Default**: `gemini-3.8-flash` (Gemini 3.8 Flash — Recommended / Stable)
- **Advanced**: `gemini-3.1-pro-preview` (Gemini 3.1 Pro Preview — Advanced Reasoning)
- Used optionally for mixed Persian-English transcript refinement (`Grammar`, `Formal`, `Summarize`, `Translate`, `Custom`) and online audio transcription via Google's `v1beta` `generateContent` endpoint with Gemini 3.x `thinkingConfig` (`thinkingLevel: "low"`). Legacy `gemini-2.x` settings are automatically migrated to `gemini-3.8-flash` while preserving your API key and preferences.

---

## 🛠️ Building from Source

### Prerequisites
- **Rust**: Version 1.80 or later (`rustup default stable`)
- **Node.js**: Version 20 or 22 (`npm install -g npm`)
- **C++ Build Tools**: Visual Studio C++ build tools with Windows 10/11 SDK (Windows) or Xcode Command Line Tools (macOS) or `build-essential libwebkit2gtk-4.1-dev libasound2-dev cmake` (Linux).

### Build Steps
```bash
# 1. Clone repository
git clone https://github.com/amirrezamortazavifard/VoxaLocal.git
cd VoxaLocal

# 2. Install frontend dependencies
npm install

# 3. Run backend tests to verify engine integrity
cargo test --manifest-path src-tauri/Cargo.toml

# 4. Start local development mode
npm run tauri dev

# 5. Build production release bundle
npm run tauri build
```

---

## ⌨️ Default Shortcuts

| Action | Shortcut | Description |
|---|---|---|
| **Toggle Quick Dictation** | `Ctrl + Shift + B` | Opens the floating bottom-center dictation modal and starts listening immediately |
| **Stop Recording & Review** | `Enter` | Stops live recording and allows reviewing and copying the transcribed text |
| **Close Modal** | `Escape` | Dismisses the floating dictation modal |
| **Copy Text** | `Ctrl + C` or Copy Button | Copies the transcribed text to clipboard |

---

## 📄 License & Attribution

- **VoxaLocal** is licensed under the **GNU General Public License v3.0 or later ([GPL-3.0-or-later](LICENSE))**.
- **TinyASR**: (c) Dmitry Karaush, licensed under GPL-3.0.
- **Silero VAD**: (c) Silero Team, licensed under MIT License.
- Detailed notices and third-party license attributions are available in [LICENSE](LICENSE).
