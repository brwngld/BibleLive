import { useEffect, useState } from "react";
import { onOnlineStatus, voiceApi, type OnlineStatus } from "./api";

type Run = (fn: () => Promise<unknown>) => Promise<void>;

const MODES = [
  ["manual", "Manual", "Only you change the displays."],
  ["assisted", "Assisted", "Suggests what it hears; you choose what to show."],
  ["automatic", "Automatic", "Shows sure verses by itself, with a moment to undo. Songs wait for you."],
] as const;

/** Which display Automatic mode uses. */
export function AutoTarget({ run }: { run: Run }) {
  const [target, setTarget] = useState("auto");
  useEffect(() => {
    run(async () => setTarget(await voiceApi.autoTarget()));
  }, [run]);
  return (
    <select
      aria-label="Automatic mode shows on"
      value={target}
      onChange={(e) => {
        const t = e.currentTarget.value;
        run(() => voiceApi.setAutoTarget(t).then(() => setTarget(t)));
      }}
    >
      <option value="auto">First display set to Auto</option>
      {[1, 2, 3, 4, 5].map((n) => (
        <option key={n} value={String(n)}>
          Display {n}
        </option>
      ))}
    </select>
  );
}

/** How much the app may do with what it hears. */
export default function ListenMode({ run, explain }: { run: Run; explain?: boolean }) {
  const [mode, setMode] = useState("assisted");
  const [online, setOnline] = useState<OnlineStatus | null>(null);
  useEffect(() => {
    run(async () => setMode(await voiceApi.getMode()));
    run(async () => setOnline(await voiceApi.online()));
    const status = onOnlineStatus(setOnline);
    return () => void status.then((off) => off());
  }, [run]);
  return (
    <>
      <div className="segmented" role="group" aria-label="Listening mode">
        {MODES.map(([id, label, hint]) => (
          <button
            key={id}
            title={hint}
            aria-pressed={mode === id}
            onClick={() => run(() => voiceApi.setMode(id).then(() => setMode(id)))}
          >
            {label}
          </button>
        ))}
      </div>
      {explain && <p className="hint">{MODES.find(([id]) => id === mode)?.[2]}</p>}
      {online?.enabled && (
        <p className="hint" role="status">
          {online.problem ? (
            <span className="warn-text">
              Twi listening has paused. {online.problem} English listening continues.
            </span>
          ) : (
            "Twi listening is on. Speech is sent to Google while the app listens."
          )}
        </p>
      )}
      {mode === "automatic" && (
        <label className="inline">
          Shows on
          <AutoTarget run={run} />
        </label>
      )}
    </>
  );
}
