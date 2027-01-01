import type { ContentItem, ContentSummary, Hymnal, SearchHit, Section } from "./types";

/** Helpers for songs and hymns. A part is written once in `body.sections`;
 *  `body.order` lists the positions in the order they are sung. */

export const LANGUAGES = [
  { value: "en", label: "English" },
  { value: "tw", label: "Twi" },
  { value: "fat", label: "Fante" },
  { value: "ee", label: "Ewe" },
  { value: "gaa", label: "Ga" },
];

export const isSong = (i: { itemType: string }) => i.itemType === "song" || i.itemType === "hymn";

export const hymnalsOf = (item: ContentItem) => (item.metadata.hymnals as Hymnal[] | undefined) ?? [];

/** Older imports kept a list of authors. */
export const writerOf = (item: ContentItem) =>
  String(item.metadata.author ?? (item.metadata.authors as string[] | undefined)?.join(", ") ?? "");

/** Year and owner, and the song's number in the CCLI catalogue. */
export const copyrightOf = (item: ContentItem) => String(item.metadata.copyright ?? "");
export const ccliOf = (item: ContentItem) => String(item.metadata.ccli ?? "");

export function orderOf(item: ContentItem): number[] {
  const count = item.body.sections?.length ?? 0;
  const order = ((item.body.order as number[] | undefined) ?? []).filter((n) => n >= 0 && n < count);
  return order.length ? order : Array.from({ length: count }, (_, i) => i);
}

/** Where a song starts, as the queue and the displays know it. */
export function firstPart(item: ContentItem) {
  const i = orderOf(item)[0] ?? 0;
  const label = (item.body.sections?.[i]?.label || `Section ${i + 1}`).trim();
  const slug = label.toLowerCase().split(/[^a-z0-9]+/).filter(Boolean).join("-");
  return { label, key: slug ? `${slug}-${i + 1}` : `section-${i + 1}` };
}

/** "Verse 2, 88% match": where the words are, and how sure it is unless
 *  every word is there. */
export const placeOfHit = (h: SearchHit) =>
  h.sectionLabel + ((h.score ?? 1) < 0.97 ? `, ${Math.round(h.score! * 100)}% match` : "");

export const isChorus = (s: Pick<Section, "label">) => /^(chorus|refrain)/i.test(s.label.trim());

export const place = (h: Hymnal) => `${h.book} ${h.number}`.trim();

/** Letters many keyboards lack: "Onyankopɔn" is found by "onyankopon". */
const plain = (s: string) =>
  s.toLowerCase().replace(/ɔ/g, "o").replace(/ɛ/g, "e").replace(/ŋ/g, "n").replace(/ɖ/g, "d").replace(/ƒ/g, "f");
const wordsOf = (s: string) => plain(s).split(/[^\p{L}\p{N}]+/u).filter(Boolean);

/** Whether "427", "MHB 427" or "methodist 427" means this place. */
function isAt(h: Hymnal, query: string) {
  const words = wordsOf(query);
  if (!h.number || words.pop() !== plain(h.number)) return false;
  const names = wordsOf(h.book);
  return (
    words.join("") === names.map((n) => n[0]).join("") ||
    words.every((w) => names.some((n) => n.startsWith(w)))
  );
}

export const hasNumber = (i: ContentSummary, query: string) => i.hymnals.some((h) => isAt(h, query));

export const matches = (i: ContentSummary, query: string) =>
  hasNumber(i, query) || wordsOf(query).every((w) => plain(i.title).includes(w));

const byNumber = (a: string, b: string) => a.localeCompare(b, undefined, { numeric: true });

/** Songs under the hymn books they are in, each in the order of the book. */
export function groupByBook(items: ContentSummary[]) {
  const books = new Map<string, { item: ContentSummary; number: string }[]>();
  for (const item of items)
    for (const h of item.hymnals)
      books.set(h.book, [...(books.get(h.book) ?? []), { item, number: h.number }]);
  return [...books]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([book, songs]) => ({ book, songs: songs.sort((a, b) => byNumber(a.number, b.number) || a.item.title.localeCompare(b.item.title)) }));
}
