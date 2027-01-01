import { useLayoutEffect, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { fontFor, reachesCredit, type SlotView } from "./api";
import SpeakerView from "./SpeakerView";
import { useFontsLoaded } from "./useFontsLoaded";
import VerseText from "./VerseText";

/** Nothing loaded. A blanked display also has kind "blank" but keeps its title. */
export function isEmpty(v: SlotView) {
  return v.content.kind === "blank" && !v.content.title && !v.content.label;
}

/** What a display holds, in a few words. */
export function slotLabel(v: SlotView) {
  if (isEmpty(v)) return "Empty";
  return v.content.label || v.content.title || v.content.kind;
}

/**
 * A scaled copy of one display's output, so line breaks match what the room
 * sees. Sizes and spacing mirror OutputWindow and .output-*, with the preview
 * as the container (cqw/cqh) in place of the window (vw/vh): change both.
 */
export default function StagePreview({ view, aspect }: { view: SlotView; aspect: number }) {
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const fontsLoaded = useFontsLoaded();
  const c = view.content;
  const style = c.style;
  const hidden = c.kind === "blank";
  const left = style.align === "left";

  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const lyrics = c.kind === "lyrics";
  const share = lyrics ? style.fontSize * 0.72 : style.fontSize;

  useLayoutEffect(() => {
    const screen = box.current;
    if (!screen || !width) return;
    // Both columns of a two-version verse shrink together.
    const els = [...screen.querySelectorAll<HTMLElement>(".stage-copy")];
    const height = screen.clientHeight;
    let size = (share / 100) * width;
    const apply = () => els.forEach((el) => (el.style.fontSize = `${size}px`));
    apply();
    const credit = screen.querySelector<HTMLElement>(".stage-credit");
    for (
      let i = 0;
      i < 60 &&
      (els.some((el) => el.scrollHeight > height * 0.86 || el.scrollWidth > width * 0.96) ||
        (els.length > 0 && reachesCredit(els[0], credit)));
      i++
    ) {
      size *= 0.94;
      apply();
    }
  }, [c, share, width, hidden, fontsLoaded]);

  if (view.speaker) {
    return (
      <div className="stage-fit" style={{ "--aspect": aspect } as React.CSSProperties}>
        <div ref={box} className="stage-screen">
          <SpeakerView view={view} />
        </div>
      </div>
    );
  }

  const copy = (ls: string[], verses?: string[]) => (
    <div className="stage-copy">
      {c.kind === "scripture" ? (
        <VerseText lines={ls} verses={verses} />
      ) : (
        ls.map((l, i) => <div key={i}>{l || "\u00A0"}</div>)
      )}
    </div>
  );

  return (
    <div className="stage-fit" style={{ "--aspect": aspect } as React.CSSProperties}>
      <div
        ref={box}
        className="stage-screen"
        style={{
          backgroundColor: hidden ? "#000" : style.bgColor,
          justifyContent: left && c.kind !== "image" && !hidden ? "flex-start" : "center",
          backgroundImage:
            !hidden && c.kind !== "image" && c.kind !== "video" && style.bgImage
              ? `url("${convertFileSrc(style.bgImage)}")`
              : undefined,
        }}
      >
        {hidden ? (
          <p className="stage-note">
            {isEmpty(view) ? "Nothing on this display yet" : `Blank. ${slotLabel(view)} is ready to come back.`}
          </p>
        ) : c.kind === "image" && c.imagePath ? (
          <img src={convertFileSrc(c.imagePath)} alt={c.title} />
        ) : c.kind === "video" ? (
          <p className="stage-note">Video: {c.title}</p>
        ) : (
          <div
            className={"stage-text" + (lyrics ? " lyrics" : "") + (c.pair ? " pair" : "")}
            style={{
              fontFamily: fontFor(style.fontFamily, c),
              color: style.textColor,
              textAlign: left ? "left" : "center",
              paddingLeft: left ? (c.pair ? "5cqw" : "7cqw") : undefined,
              textShadow: (style.textShadow ?? true) ? "0 0.1cqw 0.7cqw rgba(0,0,0,0.85)" : "none",
            }}
          >
            {c.pair ? (
              <div className="stage-pair">
                <div>
                  {copy(c.lines, c.verses)}
                  <small>{c.version}</small>
                </div>
                <div>
                  {copy(c.pair.lines, c.pair.verses)}
                  <small>{c.pair.version}</small>
                </div>
              </div>
            ) : (
              copy(c.lines, c.verses)
            )}
            <div
              className="stage-label"
              style={{ fontSize: `${style.fontSize * (lyrics ? 0.32 : 0.5)}cqw` }}
            >
              {lyrics ? [c.title, c.label].filter(Boolean).join(" · ") : c.label}
            </div>
          </div>
        )}
        {!hidden && c.credit && (
          <div
            className="stage-credit"
            style={{
              fontFamily: fontFor(style.fontFamily, c),
              color: style.textColor,
              textAlign: left ? "left" : "center",
              textShadow: (style.textShadow ?? true) ? "0 0.1cqw 0.7cqw rgba(0,0,0,0.85)" : "none",
            }}
          >
            {c.credit}
          </div>
        )}
      </div>
    </div>
  );
}
