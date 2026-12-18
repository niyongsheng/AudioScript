import { invoke } from '@tauri-apps/api/core'
import { listen, emit as tauriEmit, type UnlistenFn } from '@tauri-apps/api/event'
import { t } from './i18n'
import { withTimeout } from './timeout'
import type {
  AnalyticsTier,
  AppRef,
  AudioProcessInfo,
  AudioStatus,
  EndpointConfig,
  GlossaryInput,
  GlossaryTerm,
  InputDevice,
  LanguageAlert,
  LibraryItem,
  LibrarySearchHit,
  MacSpeechStatus,
  MicRequestResult,
  ModelJobStatus,
  ModelStatus,
  ModelsList,
  OverlayConfig,
  PermissionSnapshot,
  Preferences,
  PrefsPatch,
  SessionInfo,
  SpeakerSummary,
  SystemAudioProbe,
  TaskStatus,
  TranscriptSegment,
  VoicePrintSummary,
} from './types'
import {
  AudioSourceKind,
  EngineType,
  Language,
  MicPermission,
  ModelPhase,
  type OverlayMode,
  SystemAudioVerdict,
  Theme,
  TranslateEngine,
  ZhScript,
} from './types'

export type {
  AppRef,
  AudioProcessInfo,
  AudioStatus,
  InputDevice,
  LanguageAlert,
  LibraryItem,
  LibrarySearchHit,
  MacSpeechStatus,
  ModelJobStatus,
  ModelStatus,
  ModelsList,
  OverlayConfig,
  PermissionSnapshot,
  Preferences,
  PrefsPatch,
  SpeakerSummary,
  SystemAudioProbe,
  VoicePrintSummary,
}
export {
  AudioSourceKind,
  EngineType,
  Language,
  MicPermission,
  ModelPhase,
  SystemAudioVerdict,
  Theme,
  TranslateEngine,
  ZhScript,
}

export async function call<T = unknown>(name: string, args: Record<string, unknown> = {}): Promise<T> {
  return invoke<T>('dispatch', { name, args })
}

export const EVENT = {
  segments: 'transcript://segments',
  taskState: 'transcript://state',
  overlayState: 'overlay://state',
  overlayVisibility: 'overlay://visibility',
  eggBloom: 'overlay://bloom',
  audio: 'transcript://audio',
  level: 'transcript://level',
  languageMismatch: 'transcript://language-mismatch',
  echoRisk: 'transcript://echo-risk',
  saved: 'transcript://saved',
  libraryUpdated: 'transcript://library-updated',
  deviceFallback: 'transcript://device-fallback',
  deviceLevel: 'transcript://device-level',
  modelsProgress: 'models://progress',
  updateProgress: 'update://progress',
  locale: 'app://locale',
} as const

export function on<T>(event: string, handler: (payload: T) => void): Promise<UnlistenFn> {
  return listen<T>(event, (e) => handler(e.payload))
}

export function emit<T>(event: string, payload?: T): Promise<void> {
  return tauriEmit(event, payload)
}

export interface AppInfo {
  name: string
  version: string
  platform: string
  arch: string
  osVersion?: string | null
  macSpeechSupported: boolean
  appAudioSupported: boolean
  overlayAlwaysOnTop: boolean
  mklSupported: boolean
  analyticsTier: AnalyticsTier
  builtAtMs: number | null
}

export interface AutostartState {
  enabled: boolean
}

export interface ConfigDefaults {
  overlay: OverlayConfig
  endpoint: EndpointConfig
  endpointProfiles: Record<'interpretation' | 'dictation', EndpointConfig>
}

export function appInfo(): Promise<AppInfo> {
  return call<AppInfo>('app_info')
}

export function macTranslationLanguages(): Promise<string[]> {
  return call<string[]>('mac_translation_languages')
}

export function macSpeechStatus(): Promise<MacSpeechStatus> {
  return call<MacSpeechStatus>('mac_speech_status')
}

export function macSpeechRequest(): Promise<MacSpeechStatus> {
  return call<MacSpeechStatus>('mac_speech_request')
}

export function localeGet(): Promise<string> {
  return call<string>('locale_get')
}

export interface UpdateCheckResult {
  currentVersion: string
  available: boolean
  version: string | null
  notes: string | null
}

export interface UpdateProgress {
  downloaded: number
  total: number | null
}

export function updateCheck(): Promise<UpdateCheckResult> {
  return call<UpdateCheckResult>('update_check')
}

export function updateInstall(): Promise<{ version: string }> {
  return call<{ version: string }>('update_install')
}

export function updateRestart(): Promise<null> {
  return call<null>('update_restart')
}

export interface SessionDevices {
  device?: string
  mixMicDeviceId?: string
  mixSystemDeviceId?: string
  appTargets?: AppRef[]
}

export function sessionStart(
  devices: SessionDevices = {},
  translate: TranslateEngine = TranslateEngine.LocalNmt,
  sourceLang = 'en',
  targetLang = 'zh',
  zhScript: ZhScript = ZhScript.Simplified,
  source: AudioSourceKind = AudioSourceKind.Loopback,
  recordAudio = false,
): Promise<TaskStatus> {
  return call<TaskStatus>('session_start', {
    device: devices.appTargets?.length ? null : devices.device || null,
    mixMicDeviceId: devices.mixMicDeviceId || null,
    mixSystemDeviceId: devices.mixSystemDeviceId || null,
    appTargets: devices.appTargets ?? [],
    source,
    recordAudio,
    config: { translate: { engine: translate, sourceLang, targetLang, zhScript } },
  })
}

export function audioDevices(source: AudioSourceKind = AudioSourceKind.Loopback): Promise<InputDevice[]> {
  return call<InputDevice[]>('audio_devices', { source })
}

export function audioProcesses(): Promise<AudioProcessInfo[]> {
  return call<AudioProcessInfo[]>('audio_processes')
}

export interface DeviceLevelEvent {
  source: AudioSourceKind
  device: string | null
  apps: string[]
  rms: number
}

export interface MonitorTarget {
  source: AudioSourceKind
  device: string | null
  apps?: AppRef[]
}

export function monitorStart(targets: MonitorTarget[]): Promise<null> {
  return call<null>('monitor_start', {
    targets: targets.map((target) => ({
      source: target.source,
      device: target.device || null,
      apps: target.apps ?? [],
    })),
  })
}

export function monitorStop(): Promise<null> {
  return call<null>('monitor_stop')
}

export function prefsGet(): Promise<Preferences> {
  return call<Preferences>('prefs_get')
}

export function prefsSet(patch: PrefsPatch): Promise<Preferences> {
  return call<Preferences>('prefs_set', { patch })
}

export function prefsReset(): Promise<Preferences> {
  return call<Preferences>('prefs_reset')
}

export function configDefaults(): Promise<ConfigDefaults> {
  return call<ConfigDefaults>('config_defaults')
}

const MODELS_TIMEOUT_MS = 10_000

export function modelsList(): Promise<ModelsList> {
  return withTimeout(call<ModelsList>('models_list'), MODELS_TIMEOUT_MS, t('error.modelsTimeout'))
}

export function modelDownload(modelId: string): Promise<{ jobId: string }> {
  return call<{ jobId: string }>('model_download', { modelId })
}

export function modelOpenDir(): Promise<null> {
  return call<null>('model_open_dir')
}

export function modelDirSet(path: string | null): Promise<ModelsList> {
  return call<ModelsList>('model_dir_set', { path })
}

export function modelCancel(jobId: string): Promise<{ cancelled: boolean }> {
  return call<{ cancelled: boolean }>('model_cancel', { jobId })
}

export function modelRemove(modelId: string): Promise<ModelsList> {
  return call<ModelsList>('model_remove', { modelId })
}

export function modelSelect(modelId: string): Promise<ModelsList> {
  return call<ModelsList>('model_select', { modelId })
}

export function autostartGet(): Promise<AutostartState> {
  return call<AutostartState>('autostart_get')
}

export function autostartSet(enabled: boolean): Promise<AutostartState> {
  return call<AutostartState>('autostart_set', { enabled })
}

export interface HotkeyInfo {
  id: string
  accelerator: string
  acceleratorPretty: string
  defaultAccelerator: string
  customized: boolean
  registered: boolean
}

export function shortcutsGet(): Promise<HotkeyInfo[]> {
  return call<HotkeyInfo[]>('shortcuts_get')
}

export function shortcutsSet(id: string, accelerator: string): Promise<HotkeyInfo[]> {
  return call<HotkeyInfo[]>('shortcuts_set', { id, accelerator })
}

export type SystemSettingsPane = 'microphone' | 'systemAudio' | 'speech' | 'translation'

export function openSystemSettings(pane: SystemSettingsPane = 'systemAudio'): Promise<null> {
  return call<null>('open_system_settings', { pane })
}

export type PermissionKind = Exclude<SystemSettingsPane, 'translation'>

export interface CmdPermissionError {
  kind: 'permission'
  permission: PermissionKind
  message: string
}

export function permissionOf(e: unknown): CmdPermissionError | null {
  if (typeof e !== 'object' || e === null) return null
  const c = e as Partial<CmdPermissionError>
  return c.kind === 'permission' && typeof c.message === 'string' ? (c as CmdPermissionError) : null
}

export interface CmdSettingsError {
  kind: 'settings'
  pane: SystemSettingsPane
  message: string
}

export function settingsOf(e: unknown): CmdSettingsError | null {
  if (typeof e !== 'object' || e === null) return null
  const c = e as Partial<CmdSettingsError>
  return c.kind === 'settings' && typeof c.pane === 'string' && typeof c.message === 'string'
    ? (c as CmdSettingsError)
    : null
}

export function formatCmdError(e: unknown): string {
  return permissionOf(e)?.message ?? settingsOf(e)?.message ?? String(e)
}

export function permissionStatus(): Promise<PermissionSnapshot> {
  return call<PermissionSnapshot>('permission_status')
}

export function permissionRequestMic(): Promise<MicRequestResult> {
  return call<MicRequestResult>('permission_request_mic')
}

export function permissionProbeSystemAudio(): Promise<SystemAudioProbe> {
  return call<SystemAudioProbe>('permission_probe_system_audio')
}

export function openRepo(): Promise<null> {
  return call<null>('open_repo')
}

export function openSponsor(): Promise<null> {
  return call<null>('open_sponsor')
}

export function openContact(): Promise<null> {
  return call<null>('open_contact')
}

export function openUrl(url: string): Promise<null> {
  return call<null>('open_url', { url })
}

export function openFriendApp(id: string): Promise<null> {
  return call<null>('open_friend_app', { id })
}

export function revealPath(path?: string): Promise<null> {
  return call<null>('reveal_path', path ? { path } : {})
}

export function logsExport(): Promise<{ path: string }> {
  return call<{ path: string }>('logs_export')
}

export function transcriptExport(stamp: string, path: string): Promise<{ path: string }> {
  return call<{ path: string }>('transcript_export', { stamp, path })
}

export function overlayToggle(): Promise<boolean> {
  return call<boolean>('overlay_toggle')
}

export function overlaySetMode(mode: OverlayMode): Promise<OverlayMode> {
  return call<OverlayMode>('overlay_set_mode', { mode })
}

export function overlayConfigGet(): Promise<OverlayConfig> {
  return call<OverlayConfig>('overlay_config_get')
}

export function overlayConfigSet(config: OverlayConfig): Promise<OverlayConfig> {
  return call<OverlayConfig>('overlay_config_set', { config })
}

export function overlayIsVisible(): Promise<boolean> {
  return call<boolean>('overlay_visible')
}

export function sessionStop(): Promise<TaskStatus> {
  return call<TaskStatus>('session_stop')
}

export function sessionSnapshot(): Promise<TranscriptSegment[]> {
  return call<TranscriptSegment[]>('session_snapshot')
}

export function sessionStatus(): Promise<SessionInfo> {
  return call<SessionInfo>('session_status')
}

export function sessionClear(): Promise<void> {
  return call<void>('session_clear')
}

export function debugDirOpen(): Promise<null> {
  return call<null>('debug_dir_open')
}

export function libraryList(): Promise<LibraryItem[]> {
  return call<LibraryItem[]>('library_list')
}

export function libraryRead(id: string): Promise<{ content: string }> {
  return call<{ content: string }>('library_read', { id })
}

export function librarySearch(query: string): Promise<LibrarySearchHit[]> {
  return call<LibrarySearchHit[]>('library_search', { query })
}

export function librarySaveMarkdown(id: string, content: string): Promise<null> {
  return call<null>('library_save_markdown', { id, content })
}

export function libraryUpdateTitle(id: string, title: string): Promise<null> {
  return call<null>('library_update_title', { id, title })
}

export function libraryDelete(id: string): Promise<null> {
  return call<null>('library_delete', { id })
}

export function librarySpeakers(id: string): Promise<SpeakerSummary[]> {
  return call<SpeakerSummary[]>('library_speakers', { id })
}

export function libraryRenameSpeaker(id: string, label: string, name: string): Promise<SpeakerSummary[]> {
  return call<SpeakerSummary[]>('library_rename_speaker', { id, label, name })
}

export function libraryPostprocess(id: string): Promise<null> {
  return call<null>('library_postprocess', { id })
}

export function libraryImportAudio(path: string): Promise<{ id: string }> {
  return call<{ id: string }>('library_import_audio', { path })
}

export function voiceprintsList(): Promise<VoicePrintSummary[]> {
  return call<VoicePrintSummary[]>('voiceprints_list')
}

export function voiceprintsAdd(name: string, path: string): Promise<VoicePrintSummary[]> {
  return call<VoicePrintSummary[]>('voiceprints_add', { name, path })
}

export function voiceprintsRename(id: string, name: string): Promise<VoicePrintSummary[]> {
  return call<VoicePrintSummary[]>('voiceprints_rename', { id, name })
}

export function voiceprintsDelete(id: string): Promise<VoicePrintSummary[]> {
  return call<VoicePrintSummary[]>('voiceprints_delete', { id })
}

export function voiceprintsDeleteAll(): Promise<VoicePrintSummary[]> {
  return call<VoicePrintSummary[]>('voiceprints_delete_all')
}

export function glossaryList(): Promise<GlossaryTerm[]> {
  return call<GlossaryTerm[]>('glossary_list')
}

export function glossaryUpsert(term: GlossaryInput): Promise<GlossaryTerm[]> {
  return call<GlossaryTerm[]>('glossary_upsert', { term })
}

export function glossaryDelete(id: string): Promise<GlossaryTerm[]> {
  return call<GlossaryTerm[]>('glossary_delete', { id })
}

export function glossaryDeleteAll(): Promise<GlossaryTerm[]> {
  return call<GlossaryTerm[]>('glossary_delete_all')
}

export interface HotkeyFailure {
  id: string
  accelerator: string
}

export function hotkeyFailures(): Promise<HotkeyFailure[]> {
  return call<HotkeyFailure[]>('hotkey_failures')
}
