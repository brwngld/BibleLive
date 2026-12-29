import { useState } from "react";
import Icon from "../Icon";
import * as api from "./api";
import type { ContentItem } from "./types";

const EMPTY = { label: "", text: "" };

/** Creates or edits a slide set, such as a welcome or sermon points. Each
 *  section is one slide; Next and Previous walk through them. */
export default function SlideEditor({
  edit,
  onClose,
  onSaved,
}: {
  edit: ContentItem | null;
  onClose: () => void;
  onSaved: (id: string) => void;
}) {
  const [title, setTitle] = useState(edit?.title ?? "");
  const [slides, setSlides] = useState(() => {
    const existing = (edit?.body.sections ?? []).map((s) => ({
      label: s.label,
      text: s.lines.join("\n"),
    }));
    return existing.length ? existing : [EMPTY];
  });
  const [reveal, setReveal] = useState(edit?.body.revealLines !== false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const change = (i: number, patch: Partial<typeof EMPTY>) =>
    setSlides((prev) => prev.map((s, j) => (j === i ? { ...s, ...patch } : s)));

  async function save() {
    const name = title.trim();
    const filled = slides.filter((s) => s.label.trim() || s.text.trim());
    if (!name) return setError("Give the slides a title, such as Welcome.");
    if (!filled.length) return setError("Write something on at least one slide.");
    setBusy(true);
    setError(null);
    try {
      const slug = name.toLowerCase().split(/[^a-z0-9]+/).filter(Boolean).join("-");
      const item: ContentItem = {
        id: edit?.id ?? `slide-${slug}-${Date.now() % 10000}`,
        itemType: "slide",
        title: name,
        language: edit?.language ?? "en",
        license: edit?.license ?? "public-domain",
        visibility: edit?.visibility ?? "public",
        metadata: edit?.metadata ?? {},
        body: {
          ...edit?.body,
          revealLines: reveal,
          sections: filled.map((s, i) => ({
            label: s.label.trim() || `Slide ${i + 1}`,
            lines: s.text.split(/\r?\n/).map((l) => l.trim()).filter(Boolean),
          })),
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
        className="modal fields"
        aria-label="Slides"
        onSubmit={(e) => {
          e.preventDefault();
          save();
        }}
      >
        <h2>{edit ? "Edit slides" : "New slides"}</h2>
        <label>
          Title
          <input
            autoFocus
            value={title}
            onChange={(e) => setTitle(e.currentTarget.value)}
            placeholder="Welcome"
          />
        </label>

        {slides.map((s, i) => (
          <fieldset key={i} className="slide-edit">
            <legend>Slide {i + 1}</legend>
            {slides.length > 1 && (
              <button
                type="button"
                className="quiet"
                aria-label={`Remove slide ${i + 1}`}
                onClick={() => setSlides((prev) => prev.filter((_, j) => j !== i))}
              >
                <Icon name="close" />
              </button>
            )}
            <textarea
              aria-label={`Text of slide ${i + 1}`}
              rows={3}
              value={s.text}
              onChange={(e) => change(i, { text: e.currentTarget.value })}
              placeholder="What people will read, one line per line"
            />
            <input
              aria-label={`Heading of slide ${i + 1}`}
              value={s.label}
              onChange={(e) => change(i, { label: e.currentTarget.value })}
              placeholder="Small heading under the text (optional)"
            />
          </fieldset>
        ))}
        <div className="row">
          <button type="button" onClick={() => setSlides((prev) => [...prev, EMPTY])}>
            <Icon name="plus" /> Add slide
          </button>
        </div>

        <label className="check">
          <input type="checkbox" checked={reveal} onChange={(e) => setReveal(e.currentTarget.checked)} />
          Next brings in one line at a time
        </label>

        {error && <div className="error">{error}</div>}
        <div className="row">
          <button className="primary" disabled={busy}>
            {busy ? "Saving…" : edit ? "Save slides" : "Create slides"}
          </button>
          <button type="button" onClick={onClose}>
            Cancel
          </button>
        </div>
      </form>
    </div>
  );
}
