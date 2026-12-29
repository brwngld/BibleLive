/** How the Bible reader changes chapter. Chosen in Settings, kept on this PC. */
export const ANIMATIONS = [
  ["none", "None"],
  ["fade", "Fade"],
  ["slide", "Slide"],
] as const;
export type ReaderAnimation = (typeof ANIMATIONS)[number][0];

const KEY = "bible-animation";

export function readerAnimation(): ReaderAnimation {
  const saved = localStorage.getItem(KEY);
  return ANIMATIONS.find(([id]) => id === saved)?.[0] ?? "fade";
}

export function setReaderAnimation(value: ReaderAnimation) {
  localStorage.setItem(KEY, value);
}
