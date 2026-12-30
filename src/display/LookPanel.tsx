import { useCallback, useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import DeleteButton from "../DeleteButton";
import {
  displayApi,
  FONT_OPTIONS,
  THEME_PRESETS,
  type SlotStyle,
  type SlotView,
  type ThemeTemplate,
} from "./api";

const FONT_GROUPS = [
  ["In BibleLive, same on every PC and phone (Twi and Ewe too)", FONT_OPTIONS.filter((f) => f.ours)],
  ["From Windows, with Twi and Ewe letters", FONT_OPTIONS.filter((f) => !f.ours && !f.local)],
  ["From Windows, English letters only", FONT_OPTIONS.filter((f) => f.local)],
] as const;

/** Fonts, colours and background of one display. Changes apply at once. */
export default function LookPanel({
  view,
  run,
}: {
  view: SlotView;
  run: (fn: () => Promise<unknown>) => Promise<void>;
}) {
  const [style, setStyle] = useState<SlotStyle>(view.content.style);
  const [saved, setSaved] = useState<ThemeTemplate[]>([]);
  const [chosen, setChosen] = useState("");
  const [name, setName] = useState("");

  useEffect(() => setStyle(view.content.style), [view.content.style]);

  const load = useCallback(() => displayApi.templates().then(setSaved), []);
  useEffect(() => {
    run(load);
  }, [run, load]);

  const font = FONT_OPTIONS.find((f) => f.value === style.fontFamily);
  const localFont = FONT_OPTIONS.find((f) => f.value === font?.local)?.label;

  function update(patch: Partial<SlotStyle>) {
    const next = { ...style, ...patch };
    setStyle(next);
    run(() => displayApi.setStyle(view.slot, next));
  }

  const pickBackground = () =>
    run(async () => {
      const path = await open({
        multiple: false,
        filters: [
          { name: "Background image", extensions: ["png", "jpg", "jpeg", "webp", "bmp"] },
        ],
      });
      if (typeof path === "string") update({ bgImage: path });
    });

  return (
    <div className="fields">
      <div className="field">
        Start from
        <div className="preset-grid">
          {THEME_PRESETS.map((p) => (
            <button
              key={p.name}
              title={p.hint}
              style={{
                fontFamily: p.style.fontFamily,
                color: p.style.textColor,
                background: p.style.bgColor,
              }}
              onClick={() => update(p.style)}
            >
              {p.name}
            </button>
          ))}
        </div>
      </div>

      <label>
        Font
        <select
          value={style.fontFamily}
          onChange={(e) => update({ fontFamily: e.currentTarget.value })}
        >
          {FONT_GROUPS.map(([label, fonts]) => (
            <optgroup key={label} label={label}>
              {fonts.map((f) => (
                <option key={f.value} value={f.value} style={{ fontFamily: f.value }}>
                  {f.label}
                </option>
              ))}
            </optgroup>
          ))}
        </select>
        {localFont && (
          <span className="hint">
            {font?.label} has no ɛ or ɔ, so Twi and Ewe text is shown in {localFont}.
          </span>
        )}
      </label>
      <label>
        Largest text size: {style.fontSize.toFixed(1)}
        <input
          type="range"
          min="3"
          max="12"
          step="0.5"
          value={style.fontSize}
          onChange={(e) => update({ fontSize: Number(e.currentTarget.value) })}
        />
        <span className="hint">Long passages shrink to fit the screen.</span>
      </label>
      <div className="two">
        <label>
          Text colour
          <input
            type="color"
            value={style.textColor}
            onChange={(e) => update({ textColor: e.currentTarget.value })}
          />
        </label>
        <label>
          Background
          <input
            type="color"
            value={style.bgColor}
            onChange={(e) => update({ bgColor: e.currentTarget.value })}
          />
        </label>
        <label>
          Alignment
          <select
            value={style.align ?? "center"}
            onChange={(e) => update({ align: e.currentTarget.value as SlotStyle["align"] })}
          >
            <option value="center">Centered</option>
            <option value="left">Left</option>
          </select>
        </label>
        <label>
          Change of verse
          <select
            value={style.transition ?? "none"}
            onChange={(e) =>
              update({ transition: e.currentTarget.value as SlotStyle["transition"] })
            }
          >
            <option value="none">Instant</option>
            <option value="fade">Fade</option>
            <option value="slide">Slide in</option>
          </select>
        </label>
      </div>
      <label className="check">
        <input
          type="checkbox"
          checked={style.textShadow ?? true}
          onChange={(e) => update({ textShadow: e.currentTarget.checked })}
        />
        Shadow behind the text
      </label>
      <div className="field">
        Background picture
        <span className="file-name">{style.bgImage?.split(/[\\/]/).pop() ?? "None"}</span>
        <div className="row">
          <button onClick={pickBackground}>Choose…</button>
          {style.bgImage && <button onClick={() => update({ bgImage: null })}>Remove</button>}
        </div>
      </div>

      <h2>Saved looks</h2>
      {saved.length > 0 && (
        <>
          <select
            aria-label="Saved look"
            value={chosen}
            onChange={(e) => setChosen(e.currentTarget.value)}
          >
            <option value="">Choose a saved look…</option>
            {saved.map((t) => (
              <option key={t.name} value={t.name}>
                {t.name}
              </option>
            ))}
          </select>
          <div className="row">
            <button
              disabled={!chosen}
              onClick={() => {
                const look = saved.find((t) => t.name === chosen);
                if (look) update(look.style);
              }}
            >
              Use on display {view.slot}
            </button>
            <DeleteButton
              key={chosen}
              disabled={!chosen}
              onDelete={() =>
                run(async () => {
                  await displayApi.deleteTemplate(chosen);
                  setChosen("");
                  await load();
                })
              }
            />
          </div>
        </>
      )}
      <form
        className="row"
        onSubmit={(e) => {
          e.preventDefault();
          if (name.trim())
            run(async () => {
              await displayApi.saveTemplate(name.trim(), style);
              setName("");
              await load();
            });
        }}
      >
        <input
          aria-label="Name for this look"
          placeholder="Name this look"
          value={name}
          onChange={(e) => setName(e.currentTarget.value)}
        />
        <button disabled={!name.trim()}>Save</button>
      </form>
    </div>
  );
}
