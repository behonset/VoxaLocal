import React, { useState, useEffect } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import {
  TrendingUp,
  FileText,
  Keyboard,
  FileAudio,
  Sliders,
  Radio,
  Mic,
  Copy,
  Check,
  Trash2,
  ExternalLink,
  Sparkles,
  WifiOff,
  Globe,
  KeyRound,
  Volume2,
} from 'lucide-react';
import {
  AudioLevelPayload,
  TranscriptRecord,
  QuickDictationSettings,
  ExecutionMode,
  ExecutionModePayload,
} from '../../types/asr';
import { AudioMatrixVisualizer } from './AudioMatrixVisualizer';
import { useLanguage } from '../../i18n/LanguageContext';

interface MurmureHomeProps {
  audioLevel: AudioLevelPayload;
  quickDictationSettings: QuickDictationSettings;
  isAndroid?: boolean;
  onStartMobileDictation?: () => void;
  onOpenHistoryTab: () => void;
  onOpenFileTranscribeTab: () => void;
  onOpenShortcutsTab: () => void;
  onOpenSettingsTab: () => void;
  onOpenLlmTab?: () => void;
}

type AudioMode = 'microphone' | 'combined' | 'system';

const isLoopbackDevice = (device: string | null | undefined) =>
  device === '__loopback_default__' || Boolean(device?.startsWith('loopback::'));

const getAudioMode = (devices: Array<string | null>): AudioMode => {
  const hasLoopback = devices.some(isLoopbackDevice);
  if (!hasLoopback) return 'microphone';

  const firstDevice = devices[0];
  const hasMicrophone =
    devices.length === 0 ||
    firstDevice === null ||
    devices.some((device) => Boolean(device) && !isLoopbackDevice(device));

  return hasMicrophone ? 'combined' : 'system';
};

export const MurmureHome: React.FC<MurmureHomeProps> = ({
  audioLevel,
  quickDictationSettings,
  isAndroid = false,
  onStartMobileDictation,
  onOpenHistoryTab,
  onOpenFileTranscribeTab,
  onOpenShortcutsTab,
  onOpenSettingsTab,
  onOpenLlmTab,
}) => {
  const { t, language } = useLanguage();
  const [recentRecords, setRecentRecords] = useState<TranscriptRecord[]>([]);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [totalWords, setTotalWords] = useState<number>(0);
  const [isMicTesting, setIsMicTesting] = useState(false);
  const [execMode, setExecMode] = useState<ExecutionMode>('offline');
  const [hasGeminiKey, setHasGeminiKey] = useState<boolean>(false);
  const [modeError, setModeError] = useState<string | null>(null);
  const [isModalActive, setIsModalActive] = useState<boolean>(false);
  const [audioMode, setAudioMode] = useState<AudioMode>('microphone');

  // Fetch recent dictations from local SQLite
  const loadRecentHistory = async () => {
    try {
      const records = await invoke<TranscriptRecord[]>('get_history');
      setRecentRecords(records.slice(0, 4));
      const wordsSum = records.reduce((acc, r) => acc + (r.wordCount || r.text.split(/\s+/).length), 0);
      setTotalWords(wordsSum);
    } catch (err) {
      console.error('Failed to load recent history:', err);
    }
  };

  useEffect(() => {
    loadRecentHistory();
    invoke<ExecutionModePayload>('get_execution_mode')
      .then((res) => {
        setExecMode(res.mode);
        setHasGeminiKey(res.hasApiKey);
      })
      .catch(console.error);

    invoke<string>('get_quick_dictation_state')
      .then((st) => {
        setIsModalActive(st === 'starting' || st === 'recording' || st === 'finalizing' || st === 'result');
      })
      .catch(() => {});

    invoke<Array<string | null>>('get_audio_device_config')
      .then((devices) => setAudioMode(getAudioMode(devices)))
      .catch((err) => console.error('Failed to load audio source:', err));

    const unlistenPromise = listen<ExecutionModePayload>('execution-mode://changed', (event) => {
      setExecMode(event.payload.mode);
      setHasGeminiKey(event.payload.hasApiKey);
      if (event.payload.hasApiKey) setModeError(null);
    });
    const unlistenStarted = listen('quick-dictation://started', () => setIsModalActive(true));
    const unlistenDismissed = listen('quick-dictation://dismissed', () => setIsModalActive(false));
    const unlistenError = listen('quick-dictation://error', () => setIsModalActive(false));

    return () => {
      unlistenPromise.then((fn) => fn()).catch(() => {});
      unlistenStarted.then((fn) => fn()).catch(() => {});
      unlistenDismissed.then((fn) => fn()).catch(() => {});
      unlistenError.then((fn) => fn()).catch(() => {});
    };
  }, []);

  const handleToggleAudioSource = async () => {
    const nextMode: AudioMode =
      audioMode === 'microphone'
        ? 'combined'
        : audioMode === 'combined'
          ? 'system'
          : 'microphone';
    const deviceNames =
      nextMode === 'combined'
        ? [null, '__loopback_default__']
        : nextMode === 'system'
          ? ['__loopback_default__']
          : [null];
    try {
      await invoke('select_input_device', {
        deviceNames,
      });
      setAudioMode(nextMode);
    } catch (err) {
      console.error('Failed to toggle audio source:', err);
    }
  };

  const handleSwitchMode = async (nextMode: ExecutionMode) => {
    setModeError(null);
    if (nextMode === execMode) return;
    try {
      const updated = await invoke<ExecutionModePayload>('set_execution_mode', { mode: nextMode });
      setExecMode(updated.mode);
      setHasGeminiKey(updated.hasApiKey);
    } catch (err) {
      const msg = String(err);
      if (msg.includes('GEMINI_KEY_REQUIRED')) {
        setModeError(t('geminiNeedKeyPrompt'));
      } else {
        setModeError(msg);
      }
    }
  };

  const handleCopy = async (id: string, text: string) => {
    await navigator.clipboard.writeText(text);
    setCopiedId(id);
    setTimeout(() => setCopiedId(null), 2000);
  };

  const handleDeleteItem = async (id: string) => {
    try {
      await invoke('delete_history_item', { id });
      setRecentRecords((prev) => prev.filter((r) => r.id !== id));
    } catch (err) {
      console.error('Failed to delete item:', err);
    }
  };

  const handleClearAll = async () => {
    if (!window.confirm(t('confirmClearHistory'))) return;
    try {
      await invoke('clear_history');
      setRecentRecords([]);
      setTotalWords(0);
    } catch (err) {
      console.error('Failed to clear history:', err);
    }
  };

  const handleTestModal = async () => {
    if (isModalActive) return;
    if (isAndroid && onStartMobileDictation) {
      onStartMobileDictation();
      return;
    }
    try {
      await invoke('start_quick_dictation_session');
    } catch (err) {
      console.error('Failed to launch dictation modal:', err);
    }
  };

  const formatWordCount = (count: number): string => {
    if (count >= 1000) {
      return `${(count / 1000).toFixed(1)}K`;
    }
    return `${count}`;
  };

  const formatDuration = (secs: number): string => {
    const m = Math.floor(secs / 60);
    const s = Math.round(secs % 60);
    return `${m.toString().padStart(2, '0')}:${s.toString().padStart(2, '0')}`;
  };

  return (
    <div className="flex-1 overflow-y-auto overflow-x-hidden p-3.5 sm:p-5 w-full max-w-full space-y-3.5 font-sans select-none min-w-0">
      {/* Top Header Metrics Row */}
      <div className="flex flex-wrap items-center justify-between gap-2 pb-1">
        <div className="flex items-center gap-2 min-w-0">
          <span
            className={`w-2 h-2 rounded-full shrink-0 ${
              execMode === 'online'
                ? 'bg-cyan-400 shadow-[0_0_8px_#22d3ee]'
                : 'bg-emerald-400 shadow-[0_0_8px_#34d399]'
            }`}
          />
          <span className="text-xs text-slate-300 font-medium truncate">
            {execMode === 'online' ? t('homeEngineOnline') : t('homeEngineOffline')}
          </span>
        </div>

        {/* Mode Switcher & Compact Metrics */}
        <div className="flex flex-wrap items-center gap-1.5 text-xs">
          {/* Offline / Online Mode Switcher */}
          <div
            className="inline-flex items-center p-0.5 rounded-full bg-[#151820] border border-white/10 shadow-inner"
            role="group"
            aria-label="Execution mode"
          >
            <button
              type="button"
              onClick={() => handleSwitchMode('offline')}
              className={`flex items-center gap-1 px-2.5 py-1 rounded-full text-[11px] font-semibold transition-all cursor-pointer whitespace-nowrap ${
                execMode === 'offline'
                  ? 'bg-emerald-500/20 text-emerald-300 border border-emerald-500/40'
                  : 'text-slate-400 hover:text-slate-200 border border-transparent'
              }`}
            >
              <WifiOff className="w-3 h-3 shrink-0" />
              <span>{t('modeOfflineShort')}</span>
            </button>

            <button
              type="button"
              onClick={() => handleSwitchMode('online')}
              className={`flex items-center gap-1 px-2.5 py-1 rounded-full text-[11px] font-semibold transition-all cursor-pointer whitespace-nowrap ${
                execMode === 'online'
                  ? 'bg-cyan-500/20 text-cyan-300 border border-cyan-500/40'
                  : 'text-slate-400 hover:text-slate-200 border border-transparent'
              }`}
            >
              <Globe className="w-3 h-3 shrink-0" />
              <span>{t('modeOnlineShort')}</span>
            </button>
          </div>

          {/* Speed Badge */}
          <div className="flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-[#1b232c] border border-cyan-500/20 text-cyan-300 shadow-sm font-medium text-[11px]">
            <TrendingUp className="w-3 h-3 text-emerald-400" />
            <span dir="ltr">191.4 {language === 'fa' ? 'کلمه/دقیقه' : 'wpm'}</span>
          </div>

          {/* Word Count Badge */}
          <div className="flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-[#24211a] border border-amber-500/20 text-amber-300 shadow-sm font-medium text-[11px]">
            <FileText className="w-3 h-3 text-amber-400" />
            <span dir="ltr">
              {formatWordCount(totalWords > 0 ? totalWords : 45900)} {language === 'fa' ? 'کلمه' : 'words'}
            </span>
          </div>
        </div>
      </div>

      {modeError && (
        <div className="p-2.5 rounded-xl bg-amber-500/10 border border-amber-500/30 text-amber-200 text-xs flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2 min-w-0">
            <KeyRound className="w-4 h-4 text-amber-400 shrink-0" />
            <span className="truncate">{modeError}</span>
          </div>
          {onOpenLlmTab && (
            <button
              type="button"
              onClick={onOpenLlmTab}
              className="px-3 py-1 rounded-lg bg-amber-500 hover:bg-amber-400 text-slate-950 font-bold text-[11px] transition-colors cursor-pointer shrink-0"
            >
              {t('geminiOpenSettings')}
            </button>
          )}
        </div>
      )}

      {!hasGeminiKey && execMode === 'offline' && onOpenLlmTab && (
        <div className="hidden" />
      )}

      {/* Hero Title & Description */}
      <div className="space-y-0.5">
        <h2 className="text-xl sm:text-2xl font-bold text-white tracking-tight flex items-center gap-2">
          <Sparkles className="w-5 h-5 text-cyan-400" />
          <span>{language === 'fa' ? 'خوش آمدید!' : 'Welcome to VoxaLocal!'}</span>
        </h2>
        <p className="text-xs text-slate-400">
          {t('murmureHeroSubtitle')}
        </p>
      </div>

      {/* ================= PRIMARY FEATURE: REAL-TIME GLOBAL SHORTCUT MODAL ================= */}
      <div className="bg-[#18191d] border border-cyan-500/30 rounded-xl p-4 sm:p-5 shadow-xl relative overflow-hidden space-y-3">
        {/* Subtle top ambient glow */}
        <div className="absolute inset-x-0 top-0 h-[2px] bg-gradient-to-r from-transparent via-cyan-400/80 to-transparent pointer-events-none" />

        <div className="flex flex-col gap-3">
          <div className="space-y-1 w-full min-w-0">
            <div className="flex items-center gap-2">
              <span className="flex h-2.5 w-2.5 relative shrink-0">
                <span className="animate-ping absolute inline-flex h-full w-full rounded-full bg-cyan-400 opacity-75"></span>
                <span className="relative inline-flex rounded-full h-2.5 w-2.5 bg-cyan-500"></span>
              </span>
              <h3 className="text-sm sm:text-base font-bold text-white tracking-wide">
                {t('globalDictationHeroTitle')}
              </h3>
            </div>
            <p className="text-xs text-slate-300 leading-relaxed">
              {t('globalDictationHeroDesc')}
            </p>
          </div>

          {/* Action Buttons */}
          <div className="flex flex-wrap items-center gap-2 shrink-0">
            {!isAndroid && (
              <button
                onClick={handleToggleAudioSource}
                disabled={isModalActive}
                className={`flex items-center gap-1.5 px-3 py-1.5 rounded-lg border text-xs font-semibold transition-all cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed ${
                  audioMode !== 'microphone'
                    ? 'bg-emerald-500/15 border-emerald-500/40 text-emerald-300 shadow-sm shadow-emerald-500/15'
                    : 'bg-white/[0.05] hover:bg-white/[0.09] border-white/10 text-slate-200'
                }`}
                title={t('switchAudioMode')}
              >
                {audioMode === 'microphone' ? (
                  <Mic className="w-3.5 h-3.5 text-cyan-400" />
                ) : audioMode === 'system' ? (
                  <Volume2 className="w-3.5 h-3.5 text-emerald-400" />
                ) : (
                  <span className="flex items-center">
                    <Mic className="w-3.5 h-3.5 text-cyan-400" />
                    <Volume2 className="w-3.5 h-3.5 text-emerald-400 -ml-0.5" />
                  </span>
                )}
                <span>
                  {t(
                    audioMode === 'microphone'
                      ? 'audioModeMicrophone'
                      : audioMode === 'combined'
                        ? 'audioModeCombined'
                        : 'audioModeSystem'
                  )}
                </span>
              </button>
            )}

            <button
              onClick={handleTestModal}
              disabled={isModalActive}
              className="flex items-center gap-1.5 px-3.5 py-1.5 rounded-lg bg-cyan-500 hover:bg-cyan-400 text-slate-950 font-bold text-xs shadow-md shadow-cyan-500/25 transition-all cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed"
              title="Start voice dictation"
            >
              <Radio className="w-3.5 h-3.5" />
              <span>
                {isModalActive
                  ? language === 'fa'
                    ? 'مودال فعال است'
                    : 'Modal Active'
                  : isAndroid
                    ? language === 'fa'
                      ? 'شروع دیکته صوتی'
                      : 'Start Voice Dictation'
                    : t('testDictationModal')}
              </span>
            </button>

            {!isAndroid && (
              <button
                onClick={onOpenShortcutsTab}
                className="flex items-center gap-1.5 px-3 py-1.5 rounded-lg bg-white/[0.05] hover:bg-white/[0.09] text-slate-200 border border-white/10 text-xs transition-colors cursor-pointer"
                title="Change global hotkey"
              >
                <Keyboard className="w-3.5 h-3.5 text-cyan-400" />
                <span>{t('changeShortcut')}</span>
              </button>
            )}
          </div>
        </div>

        {/* Global Shortcut Visual Keyboard Pills (Desktop only) */}
        {!isAndroid && (
        <div className="pt-2 flex flex-wrap items-center justify-between border-t border-white/[0.06] text-xs gap-2">
          <div className="flex items-center gap-2 text-slate-400">
            <span className="text-[11px]">{language === 'fa' ? 'کلید میانبر فعال سیستم:' : 'Active System Shortcut:'}</span>
            <div className="flex items-center gap-1" dir="ltr">
              {quickDictationSettings.shortcut.split('+').map((keyPart, idx) => (
                <React.Fragment key={idx}>
                  {idx > 0 && <span className="text-slate-500 text-xs">+</span>}
                  <kbd className="px-2 py-0.5 rounded-md bg-[#252830] text-cyan-300 border border-cyan-500/30 font-mono text-[11px] font-bold shadow-md shadow-black/40">
                    {keyPart.trim()}
                  </kbd>
                </React.Fragment>
              ))}
            </div>
          </div>

          <span className="text-[11px] text-slate-400 italic">
            {language === 'fa'
              ? '✨ پس از فشردن کلید، مودال در پایین صفحه باز می‌شود و امکان ویرایش و کپی فوری را به شما می‌دهد.'
              : '✨ Shortcut pops up the bottom-center desktop modal for live transcription & instant copy.'}
          </span>
        </div>
        )}
      </div>

      {/* ================= TWO CORE CAPABILITY TILES ================= */}
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
        {/* Tile 1: File Transcription */}
        <div className="bg-[#18191d] border border-white/[0.08] hover:border-amber-500/30 rounded-xl p-4 shadow-xl transition-all flex flex-col justify-between space-y-3">
          <div className="space-y-1.5">
            <div className="w-8 h-8 rounded-lg bg-amber-500/10 border border-amber-500/20 flex items-center justify-center text-amber-400">
              <FileAudio className="w-4 h-4" />
            </div>
            <h4 className="text-xs sm:text-sm font-bold text-white">
              {t('fileTranscribeCardTitle')}
            </h4>
            <p className="text-xs text-slate-400 leading-relaxed">
              {t('fileTranscribeCardDesc')}
            </p>
          </div>

          <button
            onClick={onOpenFileTranscribeTab}
            className="flex items-center justify-between w-full px-3 py-1.5 rounded-lg bg-white/[0.04] hover:bg-amber-500/15 text-slate-300 hover:text-amber-300 border border-white/10 hover:border-amber-500/30 text-xs font-semibold transition-all cursor-pointer"
          >
            <span>{t('startFileTranscribe')}</span>
            <ExternalLink className="w-3.5 h-3.5" />
          </button>
        </div>

        {/* Tile 2: Settings & Customization */}
        <div className="bg-[#18191d] border border-white/[0.08] hover:border-indigo-500/30 rounded-xl p-4 shadow-xl transition-all flex flex-col justify-between space-y-3">
          <div className="space-y-1.5">
            <div className="w-8 h-8 rounded-lg bg-indigo-500/10 border border-indigo-500/20 flex items-center justify-center text-indigo-400">
              <Sliders className="w-4 h-4" />
            </div>
            <h4 className="text-xs sm:text-sm font-bold text-white">
              {t('settingsCardTitle')}
            </h4>
            <p className="text-xs text-slate-400 leading-relaxed">
              {t('settingsCardDesc')}
            </p>
          </div>

          <button
            onClick={onOpenSettingsTab}
            className="flex items-center justify-between w-full px-3 py-1.5 rounded-lg bg-white/[0.04] hover:bg-indigo-500/15 text-slate-300 hover:text-indigo-300 border border-white/10 hover:border-indigo-500/30 text-xs font-semibold transition-all cursor-pointer"
          >
            <span>{t('openSettings')}</span>
            <ExternalLink className="w-3.5 h-3.5" />
          </button>
        </div>
      </div>

      {/* ================= MICROPHONE HEALTH & LEVEL CHECK ================= */}
      <div className="bg-[#18191d] border border-white/[0.08] rounded-2xl p-5 shadow-xl flex flex-col items-center justify-center space-y-3 relative overflow-hidden">
        <div className="flex items-center justify-between w-full px-2">
          <div className="flex items-center gap-2">
            <Mic className="w-4 h-4 text-cyan-400" />
            <h3 className="text-xs font-bold text-slate-200">
              {t('micHealthCheck')}
            </h3>
          </div>

          <button
            onClick={() => setIsMicTesting(!isMicTesting)}
            className={`flex items-center gap-1.5 px-2.5 py-1 rounded-lg border text-xs transition-colors cursor-pointer ${
              isMicTesting
                ? 'bg-cyan-500/20 border-cyan-400/40 text-cyan-300'
                : 'bg-white/[0.04] border-white/10 text-slate-400 hover:text-slate-200'
            }`}
          >
            <span className={`w-2 h-2 rounded-full ${isMicTesting ? 'bg-cyan-400 animate-pulse' : 'bg-slate-500'}`} />
            <span>{isMicTesting ? (language === 'fa' ? 'در حال پایش سیگنال' : 'Testing Active') : (language === 'fa' ? 'شروع تست' : 'Start Test')}</span>
          </button>
        </div>

        {/* LED Matrix Equalizer */}
        <AudioMatrixVisualizer level={audioLevel} isTesting={isMicTesting} isRecording={false} />

        <p className="text-[11px] text-slate-400 text-center">
          {t('micTestingDesc')}
        </p>
      </div>

      {/* ================= RECENT ACTIVITY SECTION ================= */}
      <div className="space-y-3 pt-2">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2">
            <h3 className="text-sm font-bold text-white tracking-wide">
              {t('recentActivityTitle')}
            </h3>
            <span className="text-[10px] text-slate-400 bg-white/[0.05] px-2 py-0.5 rounded-full border border-white/5">
              {recentRecords.length}
            </span>
          </div>

          {recentRecords.length > 0 && (
            <button
              onClick={handleClearAll}
              className="text-xs text-slate-500 hover:text-rose-400 flex items-center gap-1 transition-colors cursor-pointer"
            >
              <Trash2 className="w-3.5 h-3.5" />
              <span>{t('clearAllHistory')}</span>
            </button>
          )}
        </div>

        {recentRecords.length === 0 ? (
          <div className="bg-[#18191d] border border-white/[0.06] rounded-2xl p-8 text-center text-slate-500 text-xs space-y-2">
            <FileText className="w-8 h-8 text-slate-600 mx-auto" />
            <p>{language === 'fa' ? 'هنوز رونویسی انجام نشده است. کلید میانبر را فشار دهید تا اولین رونویسی شما آغاز شود.' : 'No recent transcripts yet. Press the global shortcut to start your first dictation.'}</p>
          </div>
        ) : (
          <div className="space-y-2.5">
            {recentRecords.map((item) => (
              <div
                key={item.id}
                className="bg-[#18191d] border border-white/[0.06] hover:border-white/15 rounded-xl p-3.5 transition-all flex items-center justify-between gap-4 group"
              >
                <div className="flex-1 min-w-0 space-y-1">
                  <div className="flex items-center gap-2 text-xs">
                    <span className="text-slate-300 font-semibold truncate max-w-xs">{item.title}</span>
                    <span className="text-slate-500 text-[10px]">•</span>
                    <span className="text-slate-500 text-[10px]">{item.createdAt}</span>
                    <span className="text-slate-500 text-[10px]">•</span>
                    <span className="text-cyan-400 text-[10px]">{formatDuration(item.durationSecs || 0)}</span>
                  </div>
                  <p className="text-xs text-slate-400 truncate leading-relaxed" dir="auto">
                    {item.text}
                  </p>
                </div>

                <div className="flex items-center gap-2 shrink-0">
                  <button
                    onClick={() => handleCopy(item.id, item.text)}
                    className="p-1.5 rounded-lg bg-white/[0.04] hover:bg-white/[0.08] text-slate-400 hover:text-cyan-300 transition-colors border border-white/5 cursor-pointer"
                    title="Copy transcript text"
                  >
                    {copiedId === item.id ? (
                      <Check className="w-3.5 h-3.5 text-emerald-400" />
                    ) : (
                      <Copy className="w-3.5 h-3.5" />
                    )}
                  </button>

                  <button
                    onClick={() => handleDeleteItem(item.id)}
                    className="p-1.5 rounded-lg bg-white/[0.04] hover:bg-rose-500/20 text-slate-400 hover:text-rose-300 transition-colors border border-white/5 cursor-pointer"
                    title="Delete item"
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}

        {/* View All History Link Button */}
        <div className="pt-2 flex justify-center">
          <button
            onClick={onOpenHistoryTab}
            className="text-xs text-cyan-400 hover:text-cyan-300 transition-colors flex items-center gap-1.5 px-4 py-2 rounded-xl bg-cyan-500/10 hover:bg-cyan-500/15 border border-cyan-500/20 cursor-pointer"
          >
            <span>{t('viewAllHistory')}</span>
            <ExternalLink className="w-3.5 h-3.5" />
          </button>
        </div>
      </div>
    </div>
  );
};
