export type ItemType = "bible" | "song" | "hymn" | "book" | "document" | "slide";

export interface Section {
  label: string;
  lines: string[];
}

export interface ContentItem {
  id: string;
  itemType: ItemType;
  title: string;
  language: string;
  license: string;
  visibility: string;
  metadata: Record<string, unknown>;
  body: {
    sections?: Section[];
    chapters?: string[][];
    [key: string]: unknown;
  };
}

export interface ContentSummary {
  id: string;
  itemType: ItemType;
  title: string;
  language: string;
  license: string;
  visibility: string;
  createdAt: string;
  hymnals: Hymnal[];
}

/** A place in a hymn book. A hymn can be in several. */
export interface Hymnal {
  book: string;
  number: string;
}

/** The Bibles that come with the app. Books are items `bible-{code}-{book}`,
 *  titled "John (KJV)". */
export const BIBLE_VERSIONS = [
  { code: "kjv", name: "KJV" },
  { code: "asv", name: "ASV" },
  { code: "web", name: "WEB" },
  { code: "asante", name: "Asante Twi" },
  { code: "akuapem", name: "Akuapem Twi" },
  { code: "ewe", name: "Ewe" },
] as const;

export type SortMode = "title-asc" | "title-desc" | "added-desc" | "added-asc" | "canonical";
export type Testament = "ot" | "nt" | null;

export const SORT_LABELS: { value: SortMode; label: string }[] = [
  { value: "title-asc", label: "Title, A to Z" },
  { value: "title-desc", label: "Title, Z to A" },
  { value: "canonical", label: "Bible order" },
  { value: "added-desc", label: "Newest first" },
  { value: "added-asc", label: "Oldest first" },
];

export interface SearchHit {
  itemId: string;
  sectionKey: string;
  sectionLabel: string;
  snippet: string;
  rank: number;
  itemType: ItemType;
  itemTitle: string;
  /** For a song found by its words: the share of them it has, 0 to 1. */
  score?: number;
}

export interface LibraryStats {
  total: number;
  byType: Record<string, number>;
}

export const ITEM_TYPE_LABELS: Record<ItemType, string> = {
  bible: "Bible",
  song: "Song",
  hymn: "Hymn",
  book: "Book",
  document: "Document",
  slide: "Slide",
};

export const LICENSE_OPTIONS = [
  { value: "public-domain", label: "Public domain" },
  { value: "cc0", label: "CC0" },
  { value: "cc-by", label: "CC-BY" },
  { value: "cc-by-sa", label: "CC-BY-SA" },
  { value: "copyrighted", label: "Copyrighted" },
  { value: "unknown", label: "Unknown" },
];
