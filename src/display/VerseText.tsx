import "./verse.css";

/** Verses as running text. A passage of several has their numbers in it. */
export default function VerseText({ lines, verses }: { lines: string[]; verses?: string[] }) {
  return lines.map((l, i) => (
    <span key={i}>
      <VerseNumber n={verses?.[i]} />
      {l}{" "}
    </span>
  ));
}

export function VerseNumber({ n }: { n?: string }) {
  return n ? <sup className="verse-number">{n}</sup> : null;
}
