import { useState } from "react";
import * as api from "./api";
import { ITEM_TYPE_LABELS, LICENSE_OPTIONS, type ContentItem, type ItemType } from "./types";

const TYPES: ItemType[] = ["song", "hymn", "document", "book"];

/** Adds words to the library, pasted or from a file. */
export default function ImportDialog({
  onClose,
  onImported,
}: {
  onClose: () => void;
  onImported: (item: ContentItem) => void;
}) {
  const [from, setFrom] = useState<"text" | "file">("text");
  const [title, setTitle] = useState("");
  const [itemType, setItemType] = useState<ItemType>("document");
  const [license, setLicense] = useState("unknown");
  const [text, setText] = useState("");
  const [path, setPath] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function run(fn: () => Promise<void>) {
    setBusy(true);
    setError(null);
    try {
      await fn();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  const add = () =>
    run(async () => {
      const common = { itemType, language: "en", license };
      onImported(
        from === "text"
          ? await api.importText({ ...common, title: title.trim() || "Untitled content", text })
          : await api.importFile({ ...common, title: title.trim() || null, path: path! }),
      );
    });

  return (
    // Clicking outside does not close it: that would lose pasted text.
    <div className="modal-backdrop">
      <form
        className="modal fields"
        aria-label="Import content"
        onSubmit={(e) => {
          e.preventDefault();
          add();
        }}
      >
        <h2>Import content</h2>
        <div className="segmented" role="group" aria-label="Import from">
          <button type="button" aria-pressed={from === "text"} onClick={() => setFrom("text")}>
            Paste text
          </button>
          <button type="button" aria-pressed={from === "file"} onClick={() => setFrom("file")}>
            Choose a file
          </button>
        </div>

        {from === "text" ? (
          <label>
            Text
            <textarea
              rows={9}
              value={text}
              onChange={(e) => setText(e.currentTarget.value)}
              placeholder={"[Verse 1]\nFirst line\nSecond line\n\n[Chorus]\n…"}
            />
            <span className="hint">
              A blank line starts a new part. A line like [Verse 1] or Chorus: names it.
            </span>
          </label>
        ) : (
          <div className="field">
            File
            <div className="file-row">
              <button
                type="button"
                onClick={() => run(async () => setPath((await api.pickFile()) ?? path))}
              >
                Choose…
              </button>
              <span className="file-name">{path ?? "Text, Word or song XML (OpenLyrics, OpenSong)"}</span>
            </div>
          </div>
        )}

        <label>
          Title
          <input
            value={title}
            onChange={(e) => setTitle(e.currentTarget.value)}
            placeholder={from === "file" ? "Leave empty to use the file's name" : "Untitled content"}
          />
        </label>
        <div className="two">
          <label>
            Type
            <select value={itemType} onChange={(e) => setItemType(e.currentTarget.value as ItemType)}>
              {TYPES.map((t) => (
                <option key={t} value={t}>
                  {ITEM_TYPE_LABELS[t]}
                </option>
              ))}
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
        {(license === "copyrighted" || license === "unknown") && (
          <p className="hint">
            With this licence the item is marked private and cannot be shared. For a song, the writer
            and copyright line are filled in if the words or file have them.
          </p>
        )}

        {error && <div className="error">{error}</div>}
        <div className="row">
          <button className="primary" disabled={busy || !(from === "text" ? text.trim() : path)}>
            {busy ? "Importing…" : "Import"}
          </button>
          <button type="button" onClick={onClose}>
            Cancel
          </button>
        </div>
      </form>
    </div>
  );
}
