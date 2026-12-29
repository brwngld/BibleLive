import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";

/** A banner over the lower part of a display; what is behind it stays put. */
export default function Announce({
  activeSlot,
  run,
}: {
  activeSlot: number;
  run: (fn: () => Promise<unknown>) => void;
}) {
  const [text, setText] = useState("");
  // 0 = whichever display is active.
  const [target, setTarget] = useState(0);
  const [duration, setDuration] = useState(30_000);
  const slot = target || activeSlot;

  return (
    <form
      className="announce"
      onSubmit={(e) => {
        e.preventDefault();
        if (text.trim())
          run(() => invoke("notify_display", { slot, text: text.trim(), durationMs: duration }));
      }}
    >
      <label>
        Announcement
        <textarea
          rows={3}
          value={text}
          onChange={(e) => setText(e.currentTarget.value)}
          placeholder="Lunch is served in the hall after service"
        />
      </label>
      <div className="announce-options">
        <label>
          Show on
          <select value={target} onChange={(e) => setTarget(Number(e.currentTarget.value))}>
            <option value={0}>Active display ({activeSlot})</option>
            {[1, 2, 3, 4, 5].map((n) => (
              <option key={n} value={n}>
                Display {n}
              </option>
            ))}
          </select>
        </label>
        <label>
          For
          <select value={duration} onChange={(e) => setDuration(Number(e.currentTarget.value))}>
            <option value={10_000}>10 seconds</option>
            <option value={30_000}>30 seconds</option>
            <option value={60_000}>1 minute</option>
            <option value={300_000}>5 minutes</option>
            <option value={0}>Until hidden</option>
          </select>
        </label>
      </div>
      <div className="row">
        <button className="primary" disabled={!text.trim()}>
          Show announcement
        </button>
        <button type="button" onClick={() => run(() => invoke("hide_notification", { slot }))}>
          Hide
        </button>
      </div>
    </form>
  );
}
