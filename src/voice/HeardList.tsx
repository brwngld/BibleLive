import { voiceApi, type Suggestion } from "./api";

const hint = (s: Suggestion) =>
  s.kind === "song" ? "Song" : s.kind === "online" ? "Heard online" : `${Math.round(s.confidence * 100)}% sure`;

/** Heard scripture and songs waiting for a decision, and Undo for what showed itself. */
export default function HeardList({
  pending,
  undoable,
  autoShown,
  slot,
  respond,
  run,
}: {
  pending: Suggestion[];
  undoable: Suggestion[];
  autoShown: Record<string, number>;
  /** The active display, where Show puts it. */
  slot: number;
  respond: (s: Suggestion, slot: number | null) => void;
  run: (fn: () => Promise<unknown>) => void;
}) {
  return (
    <>
      {undoable.map((s) => (
        <div key={s.id} className="undo">
          <span>
            {s.label} is on display {autoShown[s.id]}
          </span>
          <button onClick={() => run(() => voiceApi.undoAutoShow(s.id))}>Undo</button>
        </div>
      ))}
      {pending.map((s) => (
        <article key={s.id} className="heard">
          <h3>
            {s.label}
            <span className="hint">{hint(s)}</span>
          </h3>
          {s.preview && <p>{s.preview}</p>}
          <div className="row">
            <button className="primary" onClick={() => respond(s, slot)}>
              Show on {slot}
            </button>
            <button onClick={() => respond(s, null)}>Ignore</button>
          </div>
        </article>
      ))}
    </>
  );
}
