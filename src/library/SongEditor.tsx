import { useRef, useState } from "react";
import Icon from "../Icon";
import * as api from "./api";
import { ccliOf, copyrightOf, hymnalsOf, isChorus, LANGUAGES, orderOf, writerOf } from "./songs";
import { LICENSE_OPTIONS, type ContentItem, type Hymnal, type ItemType } from "./types";

interface Part {
  id: number;
  label: string;
  text: string;
}

const PART_NAMES = ["Verse 1", "Verse 2", "Verse 3", "Verse 4", "Chorus", "Pre-chorus", "Bridge", "Ending"];

/** Creates or edits a song or hymn: its parts, the order they are sung in,
 *  and where it stands in the hymn books. */
export default function SongEditor({
  edit,
  books,
  onClose,
  onSaved,
}: {
  edit: ContentItem | null;
  /** Hymn books already in the library, offered while typing. */
  books: string[];
  onClose: () => void;
  onSaved: (id: string) => void;
}) {
  // Parts are known by a number of their own, so the order survives moving,
  // renaming and removing them.
  const nextId = useRef(0);
  const part = (label: string, text: string): Part => ({ id: nextId.current++, label, text });

  const [start] = useState(() => {
    const parts = (edit?.body.sections ?? []).map((s) => part(s.label, s.lines.join("\n")));
    if (!parts.length) parts.push(part("Verse 1", ""));
    return { parts, order: edit ? orderOf(edit).map((i) => parts[i].id) : [parts[0].id] };
  });
  const [parts, setParts] = useState(start.parts);
  const [order, setOrder] = useState(start.order);
  /** The step of the order that the arrows and Remove act on. */
  const [step, setStep] = useState<number | null>(null);

  const [title, setTitle] = useState(edit?.title ?? "");
  const [itemType, setItemType] = useState<ItemType>(edit?.itemType ?? "song");
  const [writer, setWriter] = useState(edit ? writerOf(edit) : "");
  const [copyright, setCopyright] = useState(edit ? copyrightOf(edit) : "");
  const [ccli, setCcli] = useState(edit ? ccliOf(edit) : "");
  const [language, setLanguage] = useState(edit?.language ?? "en");
  const [license, setLicense] = useState(edit?.license ?? "unknown");
  const [hymnals, setHymnals] = useState<Hymnal[]>(edit ? hymnalsOf(edit) : []);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const change = (id: number, patch: Partial<Part>) =>
    setParts((prev) => prev.map((p) => (p.id === id ? { ...p, ...patch } : p)));
  const changeHymnal = (i: number, patch: Partial<Hymnal>) =>
    setHymnals((prev) => prev.map((h, j) => (j === i ? { ...h, ...patch } : h)));

  function add() {
    const verses = parts.filter((p) => /^verse/i.test(p.label.trim())).length;
    const added = part(`Verse ${verses + 1}`, "");
    setParts([...parts, added]);
    setOrder([...order, added.id]);
  }

  function remove(id: number) {
    setParts(parts.filter((p) => p.id !== id));
    setOrder(order.filter((o) => o !== id));
    setStep(null);
  }

  function move(i: number, by: number) {
    const next = [...parts];
    [next[i], next[i + by]] = [next[i + by], next[i]];
    // As long as nobody arranged the song, the order follows the page.
    if (order.join() === parts.map((p) => p.id).join()) setOrder(next.map((p) => p.id));
    setParts(next);
  }

  function moveStep(by: number) {
    if (step === null) return;
    const next = [...order];
    [next[step], next[step + by]] = [next[step + by], next[step]];
    setOrder(next);
    setStep(step + by);
  }

  /** A whole song pasted into an empty part is divided into its parts. */
  async function pasteSong(id: number, text: string) {
    try {
      const song = await api.splitSongText(text);
      const pasted = song.sections.map((s) => part(s.label, s.lines.join("\n")));
      const at = parts.findIndex((p) => p.id === id);
      setParts([...parts.slice(0, at), ...pasted, ...parts.slice(at + 1)]);
      const sung = (song.order ?? pasted.map((_, i) => i)).map((i) => pasted[i].id);
      setOrder(order.flatMap((o) => (o === id ? sung : [o])));
      setStep(null);
      // Fill in what is still empty; never replace what someone typed.
      const { credits } = song;
      setWriter((w) => w || credits.author);
      setCopyright((c) => c || credits.copyright);
      setCcli((c) => c || credits.ccli);
      if (credits.copyright) setLicense((l) => (l === "unknown" ? "copyrighted" : l));
    } catch (e) {
      setError(String(e));
    }
  }

  const chorus = parts.find(isChorus);
  const nameOf = (p: Part) => p.label.trim() || `Part ${parts.indexOf(p) + 1}`;

  async function save() {
    const name = title.trim();
    const filled = parts.filter((p) => p.text.trim());
    if (!name) return setError("Give the song a title.");
    if (!filled.length) return setError("Write the words of at least one part.");
    const sung = order.map((id) => filled.findIndex((p) => p.id === id)).filter((i) => i >= 0);
    if (!sung.length) return setError("The singing order is empty. Add at least one part to it.");
    const asWritten = sung.length === filled.length && sung.every((n, i) => n === i);

    setBusy(true);
    setError(null);
    try {
      const slug = name.toLowerCase().split(/[^a-z0-9]+/).filter(Boolean).join("-");
      const {
        authors: _old,
        author: _author,
        copyright: _copyright,
        ccli: _ccli,
        hymnals: _hymnals,
        ...metadata
      } = edit?.metadata ?? {};
      const { order: _order, ...body } = edit?.body ?? {};
      const places = hymnals
        .map((h) => ({ book: h.book.trim(), number: h.number.trim() }))
        .filter((h) => h.book);
      const item: ContentItem = {
        id: edit?.id ?? `${itemType}-${slug}-${Date.now()}`,
        itemType,
        title: name,
        language,
        license,
        visibility:
          edit && edit.license === license
            ? edit.visibility
            : license === "copyrighted" || license === "unknown"
              ? "private"
              : "public",
        metadata: {
          ...metadata,
          ...(writer.trim() && { author: writer.trim() }),
          ...(copyright.trim() && { copyright: copyright.trim() }),
          ...(ccli.trim() && { ccli: ccli.trim() }),
          ...(places.length && { hymnals: places }),
        },
        body: {
          ...body,
          sections: filled.map((p) => ({
            label: nameOf(p),
            lines: p.text.split(/\r?\n/).map((l) => l.trim()).filter(Boolean),
          })),
          ...(!asWritten && { order: sung }),
        },
      };
      await (edit ? api.updateContent(item) : api.createContent(item));
      onSaved(item.id);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    // Clicking outside does not close it: that would lose what was typed.
    <div className="modal-backdrop">
      <form
        className="modal fields song-editor"
        aria-label="Song"
        onSubmit={(e) => {
          e.preventDefault();
          save();
        }}
      >
        <h2>{edit ? "Edit song" : "New song"}</h2>
        <div className="song-title">
          <label>
            Title
            <input autoFocus value={title} onChange={(e) => setTitle(e.currentTarget.value)} />
          </label>
          <label>
            Type
            <select value={itemType} onChange={(e) => setItemType(e.currentTarget.value as ItemType)}>
              <option value="song">Song</option>
              <option value="hymn">Hymn</option>
            </select>
          </label>
        </div>

        <h3>Words</h3>
        <p className="hint">
          Write each part once. You can also paste a whole song into an empty part.
        </p>
        <datalist id="part-names">
          {PART_NAMES.map((n) => (
            <option key={n} value={n} />
          ))}
        </datalist>
        {parts.map((p, i) => (
          <fieldset key={p.id} className="song-part">
            <div className="row">
              <input
                aria-label={`Name of part ${i + 1}`}
                list="part-names"
                value={p.label}
                onChange={(e) => change(p.id, { label: e.currentTarget.value })}
              />
              <button
                type="button"
                className="quiet"
                aria-label={`Move ${nameOf(p)} up`}
                disabled={i === 0}
                onClick={() => move(i, -1)}
              >
                <Icon name="up" />
              </button>
              <button
                type="button"
                className="quiet"
                aria-label={`Move ${nameOf(p)} down`}
                disabled={i === parts.length - 1}
                onClick={() => move(i, 1)}
              >
                <Icon name="down" />
              </button>
              <button
                type="button"
                className="quiet"
                aria-label={`Remove ${nameOf(p)}`}
                disabled={parts.length === 1}
                onClick={() => remove(p.id)}
              >
                <Icon name="close" />
              </button>
            </div>
            <textarea
              aria-label={`Words of ${nameOf(p)}`}
              rows={Math.min(10, Math.max(4, p.text.split("\n").length))}
              value={p.text}
              onChange={(e) => change(p.id, { text: e.currentTarget.value })}
              onPaste={(e) => {
                const text = e.clipboardData.getData("text");
                if (p.text.trim() || !/\n\s*\n/.test(text.trim())) return;
                e.preventDefault();
                pasteSong(p.id, text);
              }}
            />
          </fieldset>
        ))}
        <div>
          <button type="button" onClick={add}>
            <Icon name="plus" /> Add part
          </button>
        </div>

        <h3>Singing order</h3>
        <p className="hint">Next follows this order. Choose a step to move or remove it.</p>
        <ol className="song-order" aria-label="Singing order">
          {order.map((id, i) => {
            const p = parts.find((x) => x.id === id)!;
            return (
              <li key={i}>
                <button
                  type="button"
                  aria-pressed={step === i}
                  onClick={() => setStep(step === i ? null : i)}
                >
                  <span className="hint">{i + 1}</span> {nameOf(p)}
                </button>
              </li>
            );
          })}
          {order.length === 0 && <li className="hint">Empty. Add the parts below.</li>}
        </ol>
        {step !== null && (
          <div className="row">
            <button type="button" disabled={step === 0} onClick={() => moveStep(-1)}>
              <Icon name="prev" /> Earlier
            </button>
            <button type="button" disabled={step === order.length - 1} onClick={() => moveStep(1)}>
              Later <Icon name="next" />
            </button>
            <button
              type="button"
              onClick={() => {
                setOrder(order.filter((_, i) => i !== step));
                setStep(null);
              }}
            >
              Remove step
            </button>
          </div>
        )}
        <div className="song-add">
          {parts.map((p) => (
            <button key={p.id} type="button" onClick={() => setOrder([...order, p.id])}>
              <Icon name="plus" /> {nameOf(p)}
            </button>
          ))}
        </div>
        <div className="row">
          {chorus && parts.length > 1 && (
            <button
              type="button"
              onClick={() => {
                setOrder(
                  parts
                    .filter((p) => p !== chorus)
                    .flatMap((p) => (/^verse/i.test(p.label.trim()) ? [p.id, chorus.id] : [p.id])),
                );
                setStep(null);
              }}
            >
              {nameOf(chorus)} after every verse
            </button>
          )}
          <button
            type="button"
            onClick={() => {
              setOrder(parts.map((p) => p.id));
              setStep(null);
            }}
          >
            As written above
          </button>
        </div>

        <h3>Details</h3>
        <div className="three">
          <label>
            Written by
            <input value={writer} onChange={(e) => setWriter(e.currentTarget.value)} />
          </label>
          <label>
            Language
            <select value={language} onChange={(e) => setLanguage(e.currentTarget.value)}>
              {LANGUAGES.map((l) => (
                <option key={l.value} value={l.value}>
                  {l.label}
                </option>
              ))}
              {!LANGUAGES.some((l) => l.value === language) && <option>{language}</option>}
            </select>
          </label>
          <label>
            Licence
            <select value={license} onChange={(e) => setLicense(e.currentTarget.value)}>
              {LICENSE_OPTIONS.map((o) => (
                <option key={o.value} value={o.value}>
                  {o.label}
                </option>
              ))}
            </select>
          </label>
        </div>
        {license !== "public-domain" && license !== "cc0" && (
          <>
            <div className="song-rights">
              <label>
                Copyright
                <input
                  value={copyright}
                  placeholder="2012 Name of the owner"
                  onChange={(e) => setCopyright(e.currentTarget.value)}
                />
              </label>
              <label>
                CCLI song number
                <input value={ccli} inputMode="numeric" onChange={(e) => setCcli(e.currentTarget.value)} />
              </label>
            </div>
            <p className="hint">Shown in small letters under the words, with the writer.</p>
          </>
        )}
        <datalist id="hymn-books">
          {books.map((b) => (
            <option key={b} value={b} />
          ))}
        </datalist>
        {hymnals.map((h, i) => (
          <div key={i} className="row song-place">
            <input
              aria-label={`Hymn book ${i + 1}`}
              list="hymn-books"
              placeholder="Methodist Hymn Book"
              value={h.book}
              onChange={(e) => changeHymnal(i, { book: e.currentTarget.value })}
            />
            <input
              aria-label={`Number in hymn book ${i + 1}`}
              placeholder="Number"
              value={h.number}
              onChange={(e) => changeHymnal(i, { number: e.currentTarget.value })}
            />
            <button
              type="button"
              className="quiet"
              aria-label={`Remove hymn book ${i + 1}`}
              onClick={() => setHymnals(hymnals.filter((_, j) => j !== i))}
            >
              <Icon name="close" />
            </button>
          </div>
        ))}
        <div>
          <button type="button" onClick={() => setHymnals([...hymnals, { book: "", number: "" }])}>
            <Icon name="plus" /> Add hymn book number
          </button>
        </div>

        {error && <div className="error">{error}</div>}
        <div className="row song-save">
          <button className="primary" disabled={busy}>
            {busy ? "Saving…" : "Save song"}
          </button>
          <button type="button" onClick={onClose}>
            Cancel
          </button>
        </div>
      </form>
    </div>
  );
}
