import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { fontFor, type SlotView } from "./api";
import { useFontsLoaded } from "./useFontsLoaded";
import { VerseNumber } from "./VerseText";
import "./speaker.css";

/**
 * The preacher's screen: what the room sees, what comes next and a clock.
 * Sized by its container, so the output window and the preview share it.
 */
export default function SpeakerView({ view }: { view: SlotView }) {
  const c = view.content;
  const { fontSize, textColor, bgColor } = c.style;
  const empty = !c.title && !c.label;
  const media = c.imagePath || c.videoPath;
  const where = view.blank ? "Screen is blank" : c.kind === "lyrics" ? c.title : c.page;

  return (
    <div className="speaker">
      <div className="speaker-view" style={{ fontFamily: fontFor(c.style.fontFamily, c), color: textColor, backgroundColor: bgColor }}>
        <header>
          <b>{empty ? "" : c.label || c.title}</b>
          <span className={view.blank ? "speaker-blank" : ""}>{empty ? "" : where}</span>
          <Clock />
        </header>
        <FitText
          size={fontSize}
          verses={c.verses}
          lines={
            empty
              ? ["Nothing on the screen yet"]
              : media
                ? [`${c.videoPath ? "Video" : "Picture"}: ${c.title}`]
                : c.lines
          }
        />
        {view.next && (
          <footer>
            <b>Next: {view.next.label}</b>
            <FitText size={fontSize * 0.55} lines={view.next.lines} verses={view.next.verses} />
          </footer>
        )}
      </div>
    </div>
  );
}

function Clock() {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const t = window.setInterval(() => setNow(new Date()), 1000);
    return () => window.clearInterval(t);
  }, []);
  return <time>{now.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}</time>;
}

/** Text at `size` percent of the screen's width, smaller if it does not fit. */
function FitText({ lines, verses, size }: { lines: string[]; verses?: string[]; size: number }) {
  const box = useRef<HTMLDivElement>(null);
  const text = lines.join("\n");
  const fontsLoaded = useFontsLoaded();

  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const fit = () => {
      let now = size;
      el.style.fontSize = `${now}cqw`;
      for (
        let i = 0;
        i < 60 && (el.scrollHeight > el.clientHeight + 1 || el.scrollWidth > el.clientWidth + 1);
        i++
      ) {
        now *= 0.94;
        el.style.fontSize = `${now}cqw`;
      }
    };
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(el);
    return () => ro.disconnect();
  }, [text, size, fontsLoaded]);

  return (
    <div ref={box} className="speaker-text">
      {lines.map((l, i) => (
        <div key={i}>
          <VerseNumber n={verses?.[i]} />
          {l || "\u00A0"}
        </div>
      ))}
    </div>
  );
}
