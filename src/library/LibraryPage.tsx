import { useCallback, useEffect, useState } from "react";
import * as api from "./api";
import BibleReader from "./BibleReader";
import ImportDialog from "./ImportDialog";
import ItemView from "./ItemView";
import SlideEditor from "./SlideEditor";
import SongEditor from "./SongEditor";
import { groupByBook, placeOfHit } from "./songs";
import Snippet from "./Snippet";
import PageError from "../PageError";
import {
  BIBLE_VERSIONS,
  ITEM_TYPE_LABELS,
  SORT_LABELS,
  type ContentItem,
  type ContentSummary,
  type ItemType,
  type LibraryStats,
  type SearchHit,
  type SortMode,
  type Testament,
} from "./types";
import "./library.css";

const TYPES = Object.keys(ITEM_TYPE_LABELS) as ItemType[];

/** What the reading side shows. Chapter and focus only matter for Bibles. */
interface Opened {
  item: ContentItem;
  chapter: number;
  focus: string | null;
}

/** LIBRARY: find something on the left, read or edit it on the right. */
export default function LibraryPage({
  importing,
  onImporting,
}: {
  /** The import dialog can also be opened from the Menu, on any page. */
  importing: boolean;
  onImporting: (open: boolean) => void;
}) {
  const [error, setError] = useState<string | null>(null);
  const [type, setType] = useState<ItemType | "all">("all");
  const [version, setVersion] = useState("all");
  const [testament, setTestament] = useState<Testament>(null);
  const [sort, setSort] = useState<SortMode>("title-asc");
  const [items, setItems] = useState<ContentSummary[] | null>(null);
  const [stats, setStats] = useState<LibraryStats | null>(null);
  const [changes, setChanges] = useState(0);

  const [query, setQuery] = useState("");
  /** Results of the last search; null while browsing. */
  const [found, setFound] = useState<{ query: string; hits: SearchHit[] } | null>(null);

  const [opened, setOpened] = useState<Opened | null>(null);
  const [slides, setSlides] = useState<{ edit: ContentItem | null } | null>(null);
  const [song, setSong] = useState<{ edit: ContentItem | null } | null>(null);
  const [hymnBook, setHymnBook] = useState("");

  const run = useCallback(async (fn: () => Promise<unknown>) => {
    setError(null);
    try {
      await fn();
    } catch (e) {
      setError(String(e));
    }
  }, []);

  useEffect(() => {
    run(async () => setStats(await api.getStats()));
  }, [run, changes]);

  // For the song editor, whatever is listed at the moment.
  const [hymnBooks, setHymnBooks] = useState<string[]>([]);
  useEffect(() => {
    run(async () => {
      const lists = await Promise.all(["hymn", "song"].map((itemType) => api.listContent({ itemType })));
      setHymnBooks(groupByBook(lists.flat()).map((b) => b.book));
    });
  }, [run, changes]);

  useEffect(() => {
    let current = true;
    run(async () => {
      const list = await api.listContent({
        itemType: type === "all" ? null : type,
        testament: type === "bible" ? testament : null,
        sort,
      });
      if (current) setItems(list);
    });
    return () => {
      current = false;
    };
  }, [run, type, testament, sort, changes]);

  const open = async (id: string, chapter = 1, focus: string | null = null) => {
    // Turning a page needs no reload of the book.
    const item = opened?.item.id === id ? opened.item : await api.getContent(id);
    setOpened({ item, chapter, focus });
  };

  /** Verse keys look like john.3.16: book, chapter, verse. */
  const openHit = (h: SearchHit) => {
    const chapter = h.sectionKey.match(/\.(\d+)\.\d+$/)?.[1];
    return open(h.itemId, Number(chapter ?? 1), h.sectionKey);
  };

  /** After an item was added or edited: fresh lists, fresh copy on the right. */
  const reopen = async (id: string) => {
    setChanges((n) => n + 1);
    setOpened({ item: await api.getContent(id), chapter: 1, focus: null });
  };

  const search = () =>
    run(async () => {
      const text = query.trim();
      setFound(text ? { query: text, hits: await api.searchContent(text) } : null);
    });

  const stopSearching = () => {
    setQuery("");
    setFound(null);
  };

  const books = groupByBook(items ?? []);
  const songs = type === "hymn" || type === "song";
  // Gone when its last hymn was deleted or another type is listed.
  const chosen = songs ? books.find((b) => b.book === hymnBook) : undefined;
  const shown: { item: ContentSummary; number?: string }[] = chosen
    ? chosen.songs
    : (items ?? [])
        .filter((i) => type !== "bible" || version === "all" || i.title.endsWith(`(${version})`))
        .map((item) => ({ item }));

  return (
    <div className="page library">
      <header className="page-bar">
        <form
          className="row search"
          role="search"
          onSubmit={(e) => {
            e.preventDefault();
            search();
          }}
        >
          <input
            type="search"
            aria-label="Search the library"
            placeholder="Type or paste words, a title or a verse"
            value={query}
            onChange={(e) => {
              setQuery(e.currentTarget.value);
              if (!e.currentTarget.value) setFound(null);
            }}
          />
          <button>Search</button>
        </form>
        <button onClick={() => setSong({ edit: null })}>New song…</button>
        <button onClick={() => setSlides({ edit: null })}>New slides…</button>
        <button onClick={() => onImporting(true)}>Import…</button>
      </header>
      <PageError error={error} onDismiss={() => setError(null)} />

      <div className="page-body">
        <section className="finder" aria-label="Items">
          {found ? (
            <div className="side-head">
              <span>
                {found.hits.length === 0 ? "Nothing" : found.hits.length} found for “{found.query}”
              </span>
              <button onClick={stopSearching}>Clear</button>
            </div>
          ) : (
            <>
              <div className="type-filter" role="group" aria-label="Type">
                {(["all", ...TYPES] as const)
                  .filter((t) => t === "all" || t === type || stats?.byType[t])
                  .map((t) => (
                    <button key={t} aria-pressed={type === t} onClick={() => setType(t)}>
                      {t === "all" ? "All" : ITEM_TYPE_LABELS[t]}
                      <span>{t === "all" ? stats?.total : (stats?.byType[t] ?? 0)}</span>
                    </button>
                  ))}
              </div>
              <div className="finder-options">
                {type === "bible" && (
                  <>
                    <select
                      aria-label="Version"
                      value={version}
                      onChange={(e) => setVersion(e.currentTarget.value)}
                    >
                      <option value="all">All versions</option>
                      {BIBLE_VERSIONS.map((v) => (
                        <option key={v.code}>{v.name}</option>
                      ))}
                    </select>
                    <select
                      aria-label="Testament"
                      value={testament ?? ""}
                      onChange={(e) => setTestament((e.currentTarget.value || null) as Testament)}
                    >
                      <option value="">Both testaments</option>
                      <option value="ot">Old Testament</option>
                      <option value="nt">New Testament</option>
                    </select>
                  </>
                )}
                {songs && books.length > 0 && (
                  <select
                    className="sort"
                    aria-label="Hymn book"
                    value={chosen?.book ?? ""}
                    onChange={(e) => setHymnBook(e.currentTarget.value)}
                  >
                    <option value="">All hymn books</option>
                    {books.map((b) => (
                      <option key={b.book} value={b.book}>
                        {b.book} ({b.songs.length})
                      </option>
                    ))}
                  </select>
                )}
                {!chosen && <select
                  className="sort"
                  aria-label="Sort by"
                  value={sort}
                  onChange={(e) => setSort(e.currentTarget.value as SortMode)}
                >
                  {SORT_LABELS.map((o) => (
                    <option key={o.value} value={o.value}>
                      {o.label}
                    </option>
                  ))}
                </select>}
              </div>
            </>
          )}

          <div className="list">
            {found
              ? found.hits.map((h) => (
                  <button
                    key={h.itemId + h.sectionKey}
                    className="list-row"
                    aria-current={
                      opened?.item.id === h.itemId && opened.focus === h.sectionKey ? "true" : undefined
                    }
                    onClick={() => run(() => openHit(h))}
                  >
                    <span className="list-title">
                      {/* A song is known by its title, a verse by its place. */}
                      <b>{h.score === undefined ? h.sectionLabel : h.itemTitle}</b>
                      <span className="hint">{h.score === undefined ? h.itemTitle : placeOfHit(h)}</span>
                    </span>
                    <Snippet text={h.snippet} />
                  </button>
                ))
              : shown.map(({ item: i, number }) => (
                  <button
                    key={i.id + (number ?? "")}
                    className="list-row"
                    aria-current={opened?.item.id === i.id ? "true" : undefined}
                    onClick={() => run(() => open(i.id))}
                  >
                    <span className="list-title">
                      <span>
                        {number && <b className="hymn-number">{number}</b>}{" "}
                        {i.title}
                      </span>
                      <span className="hint">
                        {[
                          type === "all" && ITEM_TYPE_LABELS[i.itemType],
                          i.visibility === "private" && "Private",
                        ]
                          .filter(Boolean)
                          .join(", ")}
                      </span>
                    </span>
                  </button>
                ))}
            {found?.hits.length === 0 && (
              <p className="hint">Try fewer words, or check the spelling.</p>
            )}
            {!found && items && shown.length === 0 && (
              <p className="hint">Nothing here yet. Use New song, New slides or Import to add something.</p>
            )}
          </div>
        </section>

        <section className="item-pane" aria-label="Reading">
          {!opened ? (
            <p className="stage-note">Choose something on the left to read it here.</p>
          ) : opened.item.itemType === "bible" ? (
            <BibleReader {...opened} onOpen={(id, chapter) => run(() => open(id, chapter))} />
          ) : (
            <ItemView
              key={opened.item.id}
              item={opened.item}
              onEditSlides={() => setSlides({ edit: opened.item })}
              onEditSong={() => setSong({ edit: opened.item })}
              onSave={(item) =>
                run(async () => {
                  await api.updateContent(item);
                  await reopen(item.id);
                })
              }
              onDelete={() =>
                run(async () => {
                  await api.deleteContent(opened.item.id);
                  setOpened(null);
                  setChanges((n) => n + 1);
                  if (found) {
                    const hits = found.hits.filter((h) => h.itemId !== opened.item.id);
                    setFound({ ...found, hits });
                  }
                })
              }
            />
          )}
        </section>
      </div>

      {importing && (
        <ImportDialog
          onClose={() => onImporting(false)}
          onImported={(item) => {
            onImporting(false);
            stopSearching();
            run(() => reopen(item.id));
          }}
        />
      )}
      {song && (
        <SongEditor
          edit={song.edit}
          books={hymnBooks}
          onClose={() => setSong(null)}
          onSaved={(id) => {
            setSong(null);
            run(() => reopen(id));
          }}
        />
      )}
      {slides && (
        <SlideEditor
          edit={slides.edit}
          onClose={() => setSlides(null)}
          onSaved={(id) => {
            setSlides(null);
            run(() => reopen(id));
          }}
        />
      )}
    </div>
  );
}
