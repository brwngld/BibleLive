import { useEffect, useState } from "react";
import Icon from "../Icon";
import * as api from "./api";
import { readerAnimation } from "./animation";
import { BIBLE_VERSIONS, type ContentItem, type ContentSummary } from "./types";

const withoutVersion = (title: string) => title.replace(/\s*\([^)]*\)$/, "");

/**
 * One chapter at a time, with version, book and chapter choices. Books are
 * library items named `bible-{version}-{book}`, so changing the version keeps
 * the same book and chapter.
 */
export default function BibleReader({
  item,
  chapter,
  focus,
  onOpen,
}: {
  item: ContentItem;
  chapter: number;
  /** Verse to point out, such as "john.3.16". */
  focus: string | null;
  onOpen: (id: string, chapter: number) => void;
}) {
  const [books, setBooks] = useState<ContentSummary[]>([]);
  const [, version = "kjv", book = ""] = item.id.match(/^bible-([a-z0-9]+)-(.+)$/) ?? [];
  const chapters = item.body.chapters ?? [];
  const name = String(item.metadata.book ?? withoutVersion(item.title));

  useEffect(() => {
    api
      .listContent({ itemType: "bible", sort: "canonical" })
      .then((all) => setBooks(all.filter((b) => b.id.startsWith(`bible-${version}-`))))
      .catch(console.error);
  }, [version]);

  useEffect(() => {
    if (focus) document.getElementById(`rv-${focus}`)?.scrollIntoView({ block: "center" });
  }, [focus, chapter, item.id]);

  return (
    <>
      <header className="item-head">
        <select
          aria-label="Bible version"
          value={version}
          onChange={(e) => onOpen(`bible-${e.currentTarget.value}-${book}`, chapter)}
        >
          {BIBLE_VERSIONS.map((v) => (
            <option key={v.code} value={v.code}>
              {v.name}
            </option>
          ))}
        </select>
        <select
          aria-label="Book"
          value={item.id}
          onChange={(e) => onOpen(e.currentTarget.value, 1)}
        >
          {books.length === 0 && <option value={item.id}>{name}</option>}
          {books.map((b) => (
            <option key={b.id} value={b.id}>
              {withoutVersion(b.title)}
            </option>
          ))}
        </select>
        <select
          aria-label="Chapter"
          value={chapter}
          onChange={(e) => onOpen(item.id, Number(e.currentTarget.value))}
        >
          {chapters.map((_, i) => (
            <option key={i} value={i + 1}>
              Chapter {i + 1}
            </option>
          ))}
        </select>
        <button
          className="icon-button push"
          aria-label="Previous chapter"
          disabled={chapter <= 1}
          onClick={() => onOpen(item.id, chapter - 1)}
        >
          <Icon name="prev" />
        </button>
        <button
          className="icon-button"
          aria-label="Next chapter"
          disabled={chapter >= chapters.length}
          onClick={() => onOpen(item.id, chapter + 1)}
        >
          <Icon name="next" />
        </button>
      </header>

      {/* The key gives each chapter a fresh element: it starts at the top and
          plays its animation. */}
      <div key={`${item.id}-${chapter}`} className="item-text">
        <article className={`chapter anim-${readerAnimation()}`}>
          <h2>
            {name} {chapter}
          </h2>
          <p>
            {(chapters[chapter - 1] ?? []).map((verse, i) => {
              const key = `${book}.${chapter}.${i + 1}`;
              return (
                <span key={key} id={`rv-${key}`} className={focus === key ? "verse-focus" : undefined}>
                  <sup>{i + 1}</sup> {verse}{" "}
                </span>
              );
            })}
          </p>
          {typeof item.metadata.credit === "string" && (
            <p className="chapter-credit">{item.metadata.credit}</p>
          )}
        </article>
      </div>
    </>
  );
}
