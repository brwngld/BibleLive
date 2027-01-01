import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export interface MonitorInfo {
  name: string;
  width: number;
  height: number;
  x: number;
  y: number;
  isPrimary: boolean;
}

export type SlotContent = {
  slot: number;
  kind: "scripture" | "lyrics" | "slide" | "image" | "video" | "blank";
  title: string;
  label: string;
  lines: string[];
  /** Verse number of each line, when several verses are shown together. */
  verses?: string[];
  page: string | null;
  /** Writer, owner and licence, under a song that is not free to use. */
  credit?: string;
  imagePath: string | null;
  videoPath: string | null;
  blank: boolean;
  style: SlotStyle;
  /** True when Step(+1) has more content. */
  hasNext?: boolean;
  /** Translation tag of the primary column ("KJV"), present when paired. */
  version?: string;
  /** Second column: the same verse in the paired translation. */
  pair?: { version: string; label: string; lines: string[]; verses?: string[] };
};

export interface SlotStyle {
  fontFamily: string;
  fontSize: number; // vw units on the output screen
  textColor: string;
  bgColor: string;
  /** Optional background image (absolute file path) behind the text. */
  bgImage?: string | null;
  /** Text block alignment: "center" (default) | "left". */
  align?: "center" | "left";
  /** Soft shadow behind text for legibility over busy images. */
  textShadow?: boolean;
  /** Transition when the content changes: "none" | "fade" | "slide". */
  transition?: "none" | "fade" | "slide";
}

/** Presentation-type presets: style patches applied together. A preset
 *  never touches the background image — that is chosen separately. */
export const THEME_PRESETS: { name: string; hint: string; style: Partial<SlotStyle> }[] = [
  {
    name: "Classic",
    hint: "Serif · centered · white on black",
    style: {
      fontFamily: "Georgia, 'Times New Roman', serif",
      fontSize: 6.5,
      textColor: "#ffffff",
      bgColor: "#000000",
      align: "center",
      textShadow: true,
    },
  },
  {
    name: "Cathedral",
    hint: "Serif · warm parchment on deep blue · shadowed · fades between verses",
    style: {
      fontFamily: "'Book Antiqua', 'Palatino Linotype', serif",
      fontSize: 6.0,
      textColor: "#f6efdc",
      bgColor: "#0a1230",
      align: "center",
      textShadow: true,
      transition: "fade",
    },
  },
  {
    name: "Modern",
    hint: "Clean sans · left-aligned · light on charcoal · slides between verses",
    style: {
      fontFamily: "'Segoe UI', sans-serif",
      fontSize: 5.5,
      textColor: "#f2f4f8",
      bgColor: "#14161a",
      align: "left",
      textShadow: false,
      transition: "slide",
    },
  },
  {
    name: "Lantern",
    hint: "Large serif · amber on near-black · shadowed · fades between verses",
    style: {
      fontFamily: "Cambria, serif",
      fontSize: 7.5,
      textColor: "#ffd98e",
      bgColor: "#0b0805",
      align: "center",
      textShadow: true,
      transition: "fade",
    },
  },
  {
    name: "Bulletin",
    hint: "Compact sans · left column · white on slate",
    style: {
      fontFamily: "Verdana, sans-serif",
      fontSize: 4.8,
      textColor: "#ffffff",
      bgColor: "#1f2a38",
      align: "left",
      textShadow: false,
    },
  },
];

/** Letters of Twi and Ewe that some fonts lack. */
const LOCAL_LETTERS = /[ɔƆɛƐɖƉƒƑŋŊɣƔʋƲʼẽẼ\u0300-\u036f]/;

export interface FontOption {
  value: string;
  label: string;
  /** For a font without those letters: the most similar one that has them. */
  local?: string;
  /** Comes with the app (src/fonts.css), so it looks the same on every PC and phone. */
  ours?: boolean;
}

/** The app's own fonts, then ones that come with Windows 10 and 11. Book
 *  Antiqua comes with Office; without it, Palatino takes its place. */
export const FONT_OPTIONS: FontOption[] = [
  { value: "Andika, sans-serif", label: "Andika", ours: true },
  { value: "'Charis SIL', serif", label: "Charis SIL", ours: true },
  { value: "'Fira Sans', sans-serif", label: "Fira Sans", ours: true },
  { value: "'Gentium Book Plus', serif", label: "Gentium Book Plus", ours: true },
  { value: "Montserrat, sans-serif", label: "Montserrat", ours: true },
  { value: "'Noto Sans', sans-serif", label: "Noto Sans", ours: true },
  { value: "'Noto Serif', serif", label: "Noto Serif", ours: true },
  { value: "Arial, sans-serif", label: "Arial" },
  { value: "'Arial Black', Arial, sans-serif", label: "Arial Black", local: "'Segoe UI Black', 'Segoe UI', sans-serif" },
  { value: "Bahnschrift, 'Segoe UI', sans-serif", label: "Bahnschrift" },
  { value: "Calibri, sans-serif", label: "Calibri" },
  { value: "Cambria, serif", label: "Cambria" },
  { value: "Consolas, monospace", label: "Consolas" },
  { value: "Corbel, sans-serif", label: "Corbel" },
  { value: "'Courier New', monospace", label: "Courier New" },
  { value: "Ebrima, sans-serif", label: "Ebrima" },
  { value: "'Segoe UI', sans-serif", label: "Segoe UI" },
  { value: "'Segoe UI Semibold', 'Segoe UI', sans-serif", label: "Segoe UI Semibold" },
  { value: "'Segoe UI Black', 'Segoe UI', sans-serif", label: "Segoe UI Black" },
  { value: "Tahoma, sans-serif", label: "Tahoma" },
  { value: "'Times New Roman', serif", label: "Times New Roman" },
  { value: "'Book Antiqua', 'Palatino Linotype', serif", label: "Book Antiqua", local: "Cambria, serif" },
  { value: "Candara, sans-serif", label: "Candara", local: "Corbel, sans-serif" },
  { value: "'Comic Sans MS', cursive", label: "Comic Sans MS", local: "Corbel, sans-serif" },
  { value: "Constantia, serif", label: "Constantia", local: "Cambria, serif" },
  { value: "'Franklin Gothic Medium', Arial, sans-serif", label: "Franklin Gothic", local: "'Segoe UI Semibold', 'Segoe UI', sans-serif" },
  { value: "Georgia, 'Times New Roman', serif", label: "Georgia", local: "Cambria, serif" },
  { value: "Impact, sans-serif", label: "Impact", local: "'Segoe UI Black', 'Segoe UI', sans-serif" },
  { value: "'Palatino Linotype', serif", label: "Palatino", local: "Cambria, serif" },
  { value: "'Trebuchet MS', sans-serif", label: "Trebuchet MS", local: "'Segoe UI', sans-serif" },
  { value: "Verdana, sans-serif", label: "Verdana", local: "Tahoma, sans-serif" },
];

const firstFont = (family: string) => family.split(",")[0].replace(/['"]/g, "").trim();

/** The chosen font, unless the text has letters it would borrow from another
 *  font, which look too small beside the rest. */
export function fontFor(chosen: string, c: SlotContent): string {
  const text = [c.label, c.credit ?? "", ...c.lines, ...(c.pair?.lines ?? [])].join(" ");
  if (!LOCAL_LETTERS.test(text)) return chosen;
  const name = firstFont(chosen);
  return FONT_OPTIONS.find((f) => firstFont(f.value) === name)?.local ?? chosen;
}

/** Whether the title under a song's words runs into the copyright line at the
 *  bottom of the screen. Measured without transforms, so not mid-animation. */
export function reachesCredit(words: HTMLElement, credit: HTMLElement | null) {
  const title = words.nextElementSibling as HTMLElement | null;
  const block = words.parentElement;
  if (!credit || !title || !block) return false;
  return block.offsetTop + title.offsetTop + title.offsetHeight > credit.offsetTop;
}

export interface Part {
  key: string;
  label: string;
  current: boolean;
}

/** The key that jumps to each part: 2 for "Verse 2", else the first letter of
 *  its name, so C is the chorus. Parts without numbers count from 1. M is
 *  taken: it moves a full-screen output to the next screen. */
export function partKeys(parts: Part[]): string[] {
  const used = new Set(["M"]);
  const take = (k?: string) => (k && !used.has(k) ? (used.add(k), k) : "");
  const verse = (p: Part) => /^(?:verse|stanza|slide|section|v)?\s*([1-9])$/i.exec(p.label.trim())?.[1];
  const keys = parts.map((p) => take(verse(p)));
  const counted = keys.some(Boolean);
  return keys.map(
    (k, i) => k || (counted ? "" : take(i < 9 ? String(i + 1) : "")) || take(/^[a-z]/i.exec(parts[i].label.trim())?.[0].toUpperCase()),
  );
}

/** The part a key press asks for, if any. */
export function partForKey(e: KeyboardEvent, parts: Part[]): Part | undefined {
  if (e.ctrlKey || e.altKey || e.metaKey || parts.length < 2) return undefined;
  return parts[partKeys(parts).indexOf(e.key.toUpperCase())];
}

export interface SlotView {
  slot: number;
  monitor: string | null;
  mode: "auto" | "manual" | "lock";
  blank: boolean;
  windowOpen: boolean;
  degraded: boolean;
  active: boolean;
  /** The display this one copies ("Same as display N"), or null. */
  follow: number | null;
  /** True for the speaker's view of the followed display. */
  speaker: boolean;
  /** What Next will show; only sent for the speaker's view. */
  next: { label: string; lines: string[]; verses?: string[] } | null;
  /** Second Bible version shown beside scripture: null, or a code from BIBLE_VERSIONS. */
  pairVersion: string | null;
  /** Auto-advance interval in ms (0 = off). */
  autoAdvanceMs: number;
  /** Lines of a song shown at a time (0 = the whole part). */
  lyricLines: number;
  /** The parts of the song or slide set, each once; empty for anything else. */
  parts: Part[];
  content: SlotContent;
}

export interface DisplayProfile {
  name: string;
  slots: { monitor: string | null; mode: "auto" | "manual" | "lock" }[];
}

/** A named, reusable output look saved from a display's style panel. */
export interface ThemeTemplate {
  name: string;
  style: SlotStyle;
}

export const displayApi = {
  monitors: () => invoke<MonitorInfo[]>("list_monitors"),
  slots: () => invoke<SlotView[]>("get_display_slots"),
  setMonitor: (slot: number, monitor: string | null) =>
    invoke("set_slot_monitor", { slot, monitor }),
  setMode: (slot: number, mode: string) => invoke("set_slot_mode", { slot, mode }),
  setBlank: (slot: number, blank: boolean) => invoke("set_slot_blank", { slot, blank }),
  openOutput: (slot: number) => invoke("open_slot_output", { slot }),
  closeOutput: (slot: number) => invoke("close_slot_output", { slot }),
  setScripture: (slot: number, itemId: string, keys: string[]) =>
    invoke("set_slot_scripture", { input: { slot, itemId, keys } }),
  setPair: (slot: number, version: string | null) =>
    invoke("set_slot_pair", { input: { slot, version } }),
  setFollow: (slot: number, leader: number | null, speaker = false) =>
    invoke("set_slot_follow", { slot, leader, speaker }),
  setAutoAdvance: (slot: number, seconds: number) =>
    invoke("set_slot_auto_advance", { slot, seconds }),
  templates: () => invoke<ThemeTemplate[]>("list_theme_templates"),
  saveTemplate: (name: string, style: SlotStyle) =>
    invoke("save_theme_template", { name, style }),
  deleteTemplate: (name: string) => invoke("delete_theme_template", { name }),
  setSection: (slot: number, itemId: string, key: string) =>
    invoke("set_slot_section", { input: { slot, itemId, key } }),
  setMedia: (slot: number, input: { title?: string; imagePath?: string; videoPath?: string }) =>
    invoke("set_slot_media", { input: { slot, ...input } }),
  setLyricLines: (slot: number, lines: number) => invoke("set_slot_lyric_lines", { slot, lines }),
  jump: (slot: number, key: string) => invoke("slot_jump", { slot, key }),
  step: (slot: number, delta: number) => invoke("slot_step", { slot, delta }),
  moveToNextMonitor: (slot: number) => invoke("move_slot_output_to_next_monitor", { slot }),
  setStyle: (slot: number, style: SlotStyle) => invoke("set_slot_style", { slot, style }),
  setActive: (slot: number) => invoke("set_active_display", { slot }),
  profiles: () => invoke<DisplayProfile[]>("list_display_profiles"),
  saveProfile: (name: string) => invoke("save_display_profile", { name }),
  applyProfile: (name: string) => invoke("apply_display_profile", { name }),
  deleteProfile: (name: string) => invoke("delete_display_profile", { name }),
};

export function onDisplayUpdate(cb: (v: SlotView) => void): Promise<UnlistenFn> {
  return listen<SlotView>("display-update", (ev) => cb(ev.payload));
}
