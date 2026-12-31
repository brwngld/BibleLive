import { useCallback, useEffect, useRef, useState } from "react";
import { displayApi, onDisplayUpdate } from "../display/api";
import Icon from "../Icon";
import PageError from "../PageError";
import HeardList from "./HeardList";
import ListenMode from "./ListenMode";
import { useSuggestions } from "./useSuggestions";
import { onLevel, onOnlineTranscript, onPartialTranscript, onTranscript, voiceApi, type ModelStatus } from "./api";
import "./voice.css";

/**
 * VOICE: what the microphone hears, word for word, next to the scripture and
 * songs found in it. Live Service shows the same matches in short during a service.
 */
export default function VoicePage() {
  const [error, setError] = useState<string | null>(null);
  const [listening, setListening] = useState(false);
  const [model, setModel] = useState<ModelStatus | null>(null);
  const [level, setLevel] = useState(0);
  const [lines, setLines] = useState<{ text: string; at: string; online?: boolean }[]>([]);
  /** What is being said right now; the finished line replaces it. */
  const [partial, setPartial] = useState<string | null>(null);
  const [slot, setSlot] = useState(1);
  const feed = useRef<HTMLDivElement>(null);

  const run = useCallback(async (fn: () => Promise<unknown>) => {
    setError(null);
    try {
      await fn();
    } catch (e) {
      setError(String(e));
    }
  }, []);
  const heard = useSuggestions(run);

  useEffect(() => {
    const loadSlot = () =>
      run(async () => setSlot((await displayApi.slots()).find((s) => s.active)?.slot ?? 1));
    const add = (text: string, online?: boolean) => {
      const at = new Date().toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
      setLines((prev) => [...prev, { text, at, online }].slice(-100));
    };
    loadSlot();
    run(async () => setModel(await voiceApi.modelStatus()));
    run(async () => setListening(await voiceApi.listeningStatus()));
    const subscriptions = [
      onDisplayUpdate(loadSlot),
      onLevel(setLevel),
      onPartialTranscript((e) => setPartial(e.text)),
      onTranscript((e) => {
        setPartial(null);
        add(e.text);
      }),
      onOnlineTranscript((e) => add(e.text, true)),
    ];
    return () => subscriptions.forEach((s) => s.then((off) => off()));
  }, [run]);

  useEffect(() => {
    feed.current?.scrollTo({ top: feed.current.scrollHeight });
  }, [lines, partial]);

  const toggle = () =>
    run(async () => {
      await (listening ? voiceApi.stop() : voiceApi.start());
      setListening(!listening);
      setLevel(0);
      setPartial(null);
    });

  const noModel = model !== null && !model.exists;

  return (
    <div className="page voice">
      <header className="page-bar">
        <h1>Voice</h1>
        <div
          className="meter"
          role="meter"
          aria-label="Microphone level"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={Math.round(Math.min(100, level * 1500))}
        >
          <div
            className={level > 0.004 ? "heard-level" : ""}
            style={{ width: `${Math.min(100, level * 1500)}%` }}
          />
        </div>
        <button className={listening ? "" : "primary"} disabled={noModel} onClick={toggle}>
          <Icon name="mic" /> {listening ? "Stop listening" : "Start listening"}
        </button>
      </header>
      <PageError error={error} onDismiss={() => setError(null)} />
      {noModel && (
        <div className="page-error" role="alert">
          <span>
            Listening needs a speech model, and none was found. Download one from Settings and save
            it as {model.path}
          </span>
        </div>
      )}

      <div className="page-body">
        <section className="transcript" aria-label="Transcript" ref={feed}>
          {lines.length === 0 && !partial ? (
            <p className="stage-note">
              {listening
                ? "Listening. If the bar at the top barely moves while someone speaks, raise the sensitivity in Settings."
                : "What is said appears here once you start listening."}
            </p>
          ) : (
            <ol>
              {lines.map((l, i) => (
                <li key={i}>
                  <time>{l.at}</time>
                  <span>
                    {l.online && <span className="online">Online</span>}
                    {l.text}
                  </span>
                </li>
              ))}
              {partial && (
                <li className="partial">
                  <time>Now</time>
                  {partial}…
                </li>
              )}
            </ol>
          )}
        </section>

        <aside className="side">
          <div className="side-body">
            <ListenMode run={run} explain />
            <div className="side-head">
              <h2>Heard</h2>
            </div>
            <HeardList {...heard} slot={slot} run={run} />
            {heard.pending.length === 0 && heard.undoable.length === 0 && (
              <p className="hint">Readings, quotes and songs the app recognises appear here.</p>
            )}
            {heard.earlier.length > 0 && (
              <>
                <div className="side-head">
                  <h2>Earlier</h2>
                </div>
                <ul className="earlier">
                  {heard.earlier.map((s) => (
                    <li key={s.id}>
                      {s.label}
                      <span className="hint">{s.status === "shown" ? "Shown" : "Ignored"}</span>
                    </li>
                  ))}
                </ul>
              </>
            )}
          </div>
        </aside>
      </div>
    </div>
  );
}
