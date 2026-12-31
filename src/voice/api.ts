import { invoke } from "@tauri-apps/api/core";
export type { UnlistenFn } from "@tauri-apps/api/event";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export interface AudioDeviceInfo {
  name: string;
  isDefault: boolean;
  sampleRate: number | null;
  channels: number | null;
}

export interface VoiceConfig {
  device: string | null;
  contentType: "speech" | "mixed";
  vadThreshold: number;
  /** Rolling window for live transcription while speech continues (ms). */
  partialWindowMs: number;
}

export interface AudioTestResult {
  device: string;
  peakLevel: number;
  speechDetected: boolean;
  transcript: string;
  seconds: number;
}

export interface Suggestion {
  id: string;
  /**
   * "online" is from online listening and "song" from singing; neither comes
   * with a measure of how sure it is.
   */
  kind: "reference" | "quote" | "online" | "song";
  label: string;
  itemId: string;
  sectionKey: string;
  /** What Show puts up: the verse, or the whole range it starts. */
  showKey: string;
  confidence: number;
  status: "pending" | "shown" | "ignored";
  /** Actual text that would be projected — verify before SHOW. */
  preview: string;
}

export interface ModelStatus {
  path: string;
  exists: boolean;
  sizeMb: number | null;
}

/** Twi listening through Google. The key itself never comes back to a page. */
export interface OnlineStatus {
  enabled: boolean;
  hasKey: boolean;
  problem: string | null;
}

export const voiceApi = {
  listDevices: () => invoke<AudioDeviceInfo[]>("list_audio_devices"),
  getConfig: () => invoke<VoiceConfig>("get_voice_config"),
  setConfig: (config: VoiceConfig) => invoke("set_voice_config", { config }),
  getMode: () => invoke<string>("get_listen_mode"),
  setMode: (mode: string) => invoke("set_listen_mode", { mode }),
  listeningStatus: () => invoke<boolean>("listening_status"),
  start: () => invoke("start_listening"),
  stop: () => invoke("stop_listening"),
  audioTest: () => invoke<AudioTestResult>("audio_test"),
  suggestions: () => invoke<Suggestion[]>("list_suggestions"),
  respond: (id: string, show: boolean) =>
    invoke<Suggestion>("respond_suggestion", { id, show }),
  undoAutoShow: (id: string) => invoke("undo_auto_show", { id }),
  modelStatus: () => invoke<ModelStatus>("model_status"),
  sttModel: () => invoke<string>("get_stt_model"),
  setSttModel: (model: string) => invoke("set_stt_model", { model }),
  online: () => invoke<OnlineStatus>("get_online_listening"),
  setOnline: (on: boolean) => invoke<OnlineStatus>("set_online_listening", { on }),
  saveOnlineKey: (key: string) => invoke<OnlineStatus>("save_online_key", { key }),
  removeOnlineKey: () => invoke<OnlineStatus>("remove_online_key"),
  /** "auto" (first AUTO slot) or a pinned "1".."5". */
  autoTarget: () => invoke<string>("get_voice_auto_target"),
  setAutoTarget: (target: string) => invoke("set_voice_auto_target", { target }),
  diagnostics: (seconds = 10) =>
    invoke<Record<string, unknown>>("run_voice_diagnostics", { seconds }),
};

export interface VoiceDiagnostics {
  build: string;
  device: string;
  sampleRate: number;
  channels: number;
  sampleFormat: string;
  deviceError: string | null;
  vadThreshold: number;
  contentType: string;
  rawPeak: number;
  gainApplied: number;
  levelMax: number;
  levelSeries: number[];
  segments: number;
  segmentSamples: number[];
  modelPath: string;
  transcript: string;
  notes: string[];
}

export interface TranscriptEvent {
  text: string;
}
export interface SuggestionEvent {
  suggestion: Suggestion;
  mode: string;
}
/** An Automatic-mode match projected itself; Undo is offered briefly. */
export interface AutoShownEvent {
  id: string;
  slot: number;
  undoMs: number;
}

export function onTranscript(cb: (e: TranscriptEvent) => void): Promise<UnlistenFn> {
  return listen<TranscriptEvent>("voice-transcript", (ev) => cb(ev.payload));
}
export function onPartialTranscript(cb: (e: TranscriptEvent) => void): Promise<UnlistenFn> {
  return listen<TranscriptEvent>("voice-transcript-partial", (ev) => cb(ev.payload));
}

/** The same sentence as online listening heard it, a few seconds later. */
export function onOnlineTranscript(cb: (e: TranscriptEvent) => void): Promise<UnlistenFn> {
  return listen<TranscriptEvent>("voice-online", (ev) => cb(ev.payload));
}
export function onOnlineStatus(cb: (s: OnlineStatus) => void): Promise<UnlistenFn> {
  return listen<OnlineStatus>("voice-online-status", (ev) => cb(ev.payload));
}

export function onSuggestion(cb: (e: SuggestionEvent) => void): Promise<UnlistenFn> {
  return listen<SuggestionEvent>("voice-suggestion", (ev) => cb(ev.payload));
}
export function onAutoShown(cb: (e: AutoShownEvent) => void): Promise<UnlistenFn> {
  return listen<AutoShownEvent>("voice-auto-shown", (ev) => cb(ev.payload));
}

export function onLevel(cb: (level: number) => void): Promise<UnlistenFn> {
  return listen<number>("voice-level", (ev) => cb(ev.payload));
}
