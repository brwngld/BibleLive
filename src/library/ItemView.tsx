import { useEffect, useState } from "react";
import DeleteButton from "../DeleteButton";
import { ccliOf, copyrightOf, hymnalsOf, isSong, orderOf, place, writerOf } from "./songs";
import { ITEM_TYPE_LABELS, LICENSE_OPTIONS, type ContentItem, type ItemType } from "./types";

/** A hymn, song, slide set, book or document, with its details and actions. */
export default function ItemView({
  item,
  onSave,
  onEditSlides,
  onEditSong,
  onDelete,
}: {
  item: ContentItem;
  onSave: (item: ContentItem) => void;
  onEditSlides: () => void;
  onEditSong: () => void;
  onDelete: () => void;
}) {
  const [draft, setDraft] = useState<ContentItem | null>(null);
  // A saved item comes back as a new object; if saving fails the form stays.
  useEffect(() => setDraft(null), [item]);
  const sections = item.body.sections ?? [];
  const order = orderOf(item);
  const arranged = order.length !== sections.length || order.some((n, i) => n !== i);
  const [copyright, ccli] = [copyrightOf(item), ccliOf(item)];
  const about = isSong(item)
    ? [
        writerOf(item),
        copyright && `© ${copyright.replace(/^©\s*/, "")}`,
        ccli && `CCLI Song ${ccli}`,
        ...hymnalsOf(item).map(place),
      ].filter(Boolean)
    : [];
  const license =
    item.license === "unknown"
      ? "unknown licence"
      : (LICENSE_OPTIONS.find((o) => o.value === item.license)?.label ?? item.license);

  return (
    <>
      <header className="item-head">
        <div className="item-name">
          <h2>{item.title}</h2>
          <span className="hint">
            {ITEM_TYPE_LABELS[item.itemType]}, {license}
            {item.visibility === "private" && ", private"}
            {about.length > 0 && ` · ${about.join(" · ")}`}
          </span>
        </div>
        {!draft && (
          <>
            {item.itemType === "slide" && <button onClick={onEditSlides}>Edit slides…</button>}
            {isSong(item) ? (
              <button onClick={onEditSong}>Edit song…</button>
            ) : (
              <button onClick={() => setDraft(item)}>Edit details</button>
            )}
            <DeleteButton onDelete={onDelete} />
          </>
        )}
      </header>

      <div className="item-text">
        {draft && (
          <form
            className="fields item-form"
            onSubmit={(e) => {
              e.preventDefault();
              onSave(draft);
            }}
          >
            <label>
              Title
              <input
                autoFocus
                value={draft.title}
                onChange={(e) => setDraft({ ...draft, title: e.currentTarget.value })}
              />
            </label>
            <div className="three">
              <label>
                Type
                <select
                  value={draft.itemType}
                  onChange={(e) => setDraft({ ...draft, itemType: e.currentTarget.value as ItemType })}
                >
                  {(Object.keys(ITEM_TYPE_LABELS) as ItemType[])
                    .filter((t) => t !== "bible")
                    .map((t) => (
                      <option key={t} value={t}>
                        {ITEM_TYPE_LABELS[t]}
                      </option>
                    ))}
                </select>
              </label>
              <label>
                Licence
                <select
                  value={draft.license}
                  onChange={(e) => setDraft({ ...draft, license: e.currentTarget.value })}
                >
                  {LICENSE_OPTIONS.map((o) => (
                    <option key={o.value} value={o.value}>
                      {o.label}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Sharing
                <select
                  value={draft.visibility}
                  onChange={(e) => setDraft({ ...draft, visibility: e.currentTarget.value })}
                >
                  <option value="public">Public</option>
                  <option value="private">Private</option>
                </select>
              </label>
            </div>
            <div className="row">
              <button className="primary" disabled={!draft.title.trim()}>
                Save details
              </button>
              <button type="button" onClick={() => setDraft(null)}>
                Cancel
              </button>
            </div>
          </form>
        )}

        {isSong(item) && item.license === "copyrighted" && !copyright && (
          <p className="hint song-sung">
            The owner of this song is not filled in. Add it under Edit song, so it is shown with the
            words.
          </p>
        )}
        {arranged && (
          <p className="hint song-sung">
            Sung in this order: {order.map((n) => sections[n].label).join(", ")}
          </p>
        )}
        {sections.map((s, i) => (
          <section key={i} className="verse-block">
            <h3>{s.label}</h3>
            {s.lines.map((line, j) => (
              <div key={j}>{line}</div>
            ))}
          </section>
        ))}
      </div>
    </>
  );
}
