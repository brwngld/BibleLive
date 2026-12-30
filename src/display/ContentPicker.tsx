import { useEffect, useState } from "react";
import { displayApi } from "./api";
import * as lib from "../library/api";
import Snippet from "../library/Snippet";
import { matches, orderOf, place, placeOfHit } from "../library/songs";
import type { ContentItem, ContentSummary, SearchHit } from "../library/types";

export type PickerKind = "scripture" | "lyrics" | "slide";

/** Search the library and put a verse/stanza on a slot. */
export default function ContentPicker({
  kind,
  slot,
  onClose,
  onPicked,
}: {
  kind: PickerKind;
  slot: number;
  onClose: () => void;
  onPicked: () => void;
}) {
  const [tab, setTab] = useState<"search" | "browse">("browse");
  const [query, setQuery] = useState("");
  const [items, setItems] = useState<ContentSummary[]>([]);
  const [hits, setHits] = useState<SearchHit[]>([]);
  const [selected, setSelected] = useState<ContentSummary | null>(null);
  const [detail, setDetail] = useState<{ key: string; label: string }[]>([]);

  // Browse state (scripture): version → book → chapter → verse.
  const [allBooks, setAllBooks] = useState<ContentSummary[]>([]);
  const [browseVersion, setBrowseVersion] = useState("KJV");
  const [browseBookId, setBrowseBookId] = useState<string | null>(null);
  const [browseBook, setBrowseBook] = useState<ContentItem | null>(null);
  const [browseChapter, setBrowseChapter] = useState(1);
  const [browseVerse, setBrowseVerse] = useState(1);
  const [browseVerseTo, setBrowseVerseTo] = useState(1);

  useEffect(() => {
    if (kind === "lyrics") {
      lib.listContent({ itemType: "hymn" }).then((r) => {
        setItems(r);
        lib.listContent({ itemType: "song" }).then((s) => setItems((prev) => [...prev, ...s]));
      });
    } else if (kind === "slide") {
      lib.listContent({ itemType: "slide" }).then(setItems);
    } else {
      lib
        .listContent({ itemType: "bible", sort: "canonical" })
        .then((r) => {
          setAllBooks(r);
          const first = r.find((b) => b.title.endsWith("(KJV)")) ?? r[0];
          if (first) setBrowseBookId(first.id);
        })
        .catch(console.error);
    }
  }, [kind]);

  // Load the chosen book to populate chapters/verses.
  useEffect(() => {
    if (kind !== "scripture" || !browseBookId) return;
    lib.getContent(browseBookId).then((b) => {
      setBrowseBook(b);
      setBrowseChapter(1);
      setBrowseVerse(1);
      setBrowseVerseTo(1);
    }).catch(console.error);
  }, [browseBookId, kind]);

  const bookChapters: string[][] = browseBook?.body.chapters ?? [];
  const bookVersions = Array.from(
    new Set(allBooks.map((b) => (b.title.match(/\(([^)]+)\)$/)?.[1] ?? "KJV"))),
  );
  const booksOfVersion = allBooks.filter((b) =>
    b.title.endsWith(`(${browseVersion})`),
  );
  const browseItem = (() => {
    if (!browseBook) return null;
    const base = browseBook.id.replace(/^bible-[a-z0-9]+-/, "");
    return { slug: base, key: browseBook.id };
  })();

  async function showBrowseVerse() {
    if (!browseItem) return;
    try {
      // Range: every verse key from the picked verse to the "to" verse
      // (backend walks the chapter, starting at the first key).
      const keys: string[] = [];
      const end = Math.max(browseVerse, browseVerseTo);
      for (let v = browseVerse; v <= end; v++) {
        keys.push(`${browseItem.slug}.${browseChapter}.${v}`);
      }
      await displayApi.setScripture(slot, browseItem.key, keys);
      onPicked();
    } catch (e) {
      alert(String(e));
    }
  }

  async function runSearch() {
    if (kind === "scripture") {
      // Direct reference or quote — search handles both.
      const results = await lib.searchContent(query);
      setHits(results.filter((h) => h.itemType === "bible"));
    } else if (kind === "slide") {
      const results = await lib.searchContent(query);
      setHits(results.filter((h) => h.itemType === "slide"));
    } else {
      setHits(await lib.findSongs(query, 10));
    }
  }

  // Songs are looked up by their words while typing.
  useEffect(() => {
    if (kind !== "lyrics" || query.trim().length < 4) return;
    let current = true;
    const t = window.setTimeout(() => {
      lib.findSongs(query, 10).then((r) => current && setHits(r)).catch(console.error);
    }, 200);
    return () => {
      current = false;
      window.clearTimeout(t);
    };
  }, [kind, query]);

  async function selectItem(item: ContentSummary) {
    setSelected(item);
    const full = await lib.getContent(item.id);
    const sections =
      full.itemType === "bible"
        ? null // scripture picker selects verses from search hits
        : // In the order they come up, each part once.
          [...new Set([...orderOf(full), ...(full.body.sections ?? []).keys()])].map((i) => {
            const label = full.body.sections![i].label || `Section ${i + 1}`;
            return { key: `${slugify(label) || "section"}-${i + 1}`, label };
          });
    setDetail(sections ?? []);
  }

  async function choose(hit?: SearchHit, sectionKey?: string) {
    try {
      if (kind === "scripture" && hit) {
        await displayApi.setScripture(slot, hit.itemId, [hit.sectionKey]);
      } else if (hit) {
        await displayApi.setSection(slot, hit.itemId, hit.sectionKey);
      } else if (selected && sectionKey) {
        await displayApi.setSection(slot, selected.id, sectionKey);
      }
      onPicked();
    } catch (e) {
      alert(String(e));
    }
  }

  function slugify(s: string) {
    return s
      .toLowerCase()
      .split(/[^a-z0-9]+/)
      .filter(Boolean)
      .join("-");
  }

  const titled = items.filter((i) => matches(i, query));

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <h2>
          {kind === "scripture" ? "Scripture" : kind === "lyrics" ? "Song or hymn" : "Slide"} for
          display {slot}
        </h2>
        {kind === "scripture" && (
          <div className="segmented" role="group" aria-label="Find by">
            <button aria-pressed={tab === "browse"} onClick={() => setTab("browse")}>
              Browse by reference
            </button>
            <button aria-pressed={tab === "search"} onClick={() => setTab("search")}>
              Search
            </button>
          </div>
        )}

        {kind === "scripture" && tab === "browse" ? (
          <div className="browse-picker">
            <div className="field-row">
              <label>
                Version
                <select
                  value={browseVersion}
                  onChange={(e) => {
                    const v = e.currentTarget.value;
                    setBrowseVersion(v);
                    const first = allBooks.find((b) => b.title.endsWith(`(${v})`));
                    if (first) setBrowseBookId(first.id);
                  }}
                >
                  {bookVersions.map((v) => (
                    <option key={v} value={v}>
                      {v}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Book
                <select
                  value={browseBookId ?? ""}
                  onChange={(e) => setBrowseBookId(e.currentTarget.value)}
                >
                  {booksOfVersion.map((b) => (
                    <option key={b.id} value={b.id}>
                      {b.title.replace(/\s*\([^)]*\)$/, "")}
                    </option>
                  ))}
                </select>
              </label>
            </div>
            <div className="field-row">
              <label>
                Chapter
                <select
                  value={browseChapter}
                  onChange={(e) => {
                    setBrowseChapter(Number(e.currentTarget.value));
                    setBrowseVerse(1);
                    setBrowseVerseTo(1);
                  }}
                >
                  {bookChapters.map((_, i) => (
                    <option key={i + 1} value={i + 1}>
                      {i + 1}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Verse
                <select
                  value={Math.min(browseVerse, (bookChapters[browseChapter - 1] ?? []).length)}
                  onChange={(e) => {
                    setBrowseVerse(Number(e.currentTarget.value));
                    setBrowseVerseTo(Number(e.currentTarget.value));
                  }}
                >
                  {(bookChapters[browseChapter - 1] ?? []).map((_, i) => (
                    <option key={i + 1} value={i + 1}>
                      {i + 1}
                    </option>
                  ))}
                </select>
              </label>
              <label title="Pick a later verse to show a range on one screen">
                To verse
                <select
                  value={Math.min(browseVerseTo, (bookChapters[browseChapter - 1] ?? []).length)}
                  onChange={(e) => setBrowseVerseTo(Number(e.currentTarget.value))}
                >
                  {(bookChapters[browseChapter - 1] ?? [])
                    .slice(browseVerse - 1)
                    .map((_, i) => (
                      <option key={browseVerse + i} value={browseVerse + i}>
                        {browseVerse + i}
                      </option>
                    ))}
                </select>
              </label>
            </div>
            <div className="browse-preview muted">
              {browseBook
                ? `${browseBook.metadata.book ?? ""} ${browseChapter}:${browseVerse}${
                    browseVerseTo > browseVerse ? `-${browseVerseTo}` : ""
                  } — ${(bookChapters[browseChapter - 1] ?? [])[browseVerse - 1] ?? ""}${
                    browseVerseTo > browseVerse ? " …" : ""
                  }`
                : "Loading…"}
            </div>
            <div className="form-actions">
              <button className="primary" disabled={!browseBook} onClick={showBrowseVerse}>
                Show on display
              </button>
            </div>
          </div>
        ) : (
          <>
            <div className="row">
              <input
                autoFocus
                value={query}
                onChange={(e) => {
                  setQuery(e.currentTarget.value);
                  setSelected(null);
                  if (kind !== "scripture") setHits([]);
                }}
                onKeyDown={(e) => e.key === "Enter" && runSearch()}
                placeholder={
                  kind === "scripture"
                    ? "Reference or words… e.g. John 3:16 / for God so loved"
                    : kind === "slide"
                      ? "Search slides…"
                      : "Title, hymn number, or words (typed or pasted)"
                }
              />
              <button onClick={runSearch}>Search</button>
            </div>

            <div className="list picker-list">
              {kind === "scripture" &&
                hits.map((h) => (
                  <button key={h.itemId + h.sectionKey} className="list-row" onClick={() => choose(h)}>
                    <b>{h.sectionLabel}</b> <span className="muted">{h.itemTitle}</span>
                    <Snippet text={h.snippet} />
                  </button>
                ))}
              {kind !== "scripture" &&
                !selected &&
                titled.map((i) => (
                  <button key={i.id} className="list-row" onClick={() => selectItem(i)}>
                    <b>{i.title}</b>{" "}
                    <span className="muted">{i.hymnals.map(place).join(", ") || i.itemType}</span>
                  </button>
                ))}
              {kind !== "scripture" &&
                !selected &&
                hits
                  .filter((h) => !titled.some((i) => i.id === h.itemId))
                  .map((h) => (
                    <button key={h.itemId + h.sectionKey} className="list-row" onClick={() => choose(h)}>
                      <b>{h.itemTitle}</b> <span className="muted">{placeOfHit(h)}</span>
                      <Snippet text={h.snippet} />
                    </button>
                  ))}
              {kind !== "scripture" &&
                selected &&
                detail.map((d) => (
                  <button key={d.key} className="list-row" onClick={() => choose(undefined, d.key)}>
                    <b>{d.label}</b>
                  </button>
                ))}
              {kind !== "scripture" && selected && (
                <button onClick={() => setSelected(null)}>
                  Back to the list
                </button>
              )}
            </div>
          </>
        )}

        <div className="form-actions">
          <button onClick={onClose}>Cancel</button>
        </div>
      </div>
    </div>
  );
}
