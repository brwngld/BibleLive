import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

interface Obs {
  on: boolean;
  /** 1–5, or 0 = the active display. */
  slot: number;
  layout: "bottom" | "full";
  url: string | null;
  connected: boolean;
}

/** The link that puts verses and songs over the camera in OBS. */
export default function ObsLink({ run }: { run: (fn: () => Promise<unknown>) => Promise<void> }) {
  const [obs, setObs] = useState<Obs | null>(null);
  const [copied, setCopied] = useState(false);
  const on = obs?.on ?? false;

  useEffect(() => {
    const refresh = () => invoke<Obs>("obs_status").then(setObs);
    run(refresh);
    if (!on) return;
    // Shows when OBS has opened the link.
    const t = window.setInterval(() => refresh().catch(() => {}), 3000);
    return () => window.clearInterval(t);
  }, [run, on]);

  if (!obs) return null;
  const save = (change: Partial<Obs>) => {
    const { on, slot, layout } = { ...obs, ...change };
    setCopied(false);
    return run(async () => setObs(await invoke<Obs>("obs_set", { settings: { on, slot, layout } })));
  };

  return (
    <div className="setting">
      <div>
        <h3>Show in OBS</h3>
        <p className="hint">
          Puts the verses and songs over your camera in OBS, for recording or live streaming.
          Announcements are not shown there.
        </p>
        {obs.url && (
          <ol className="hint obs-steps">
            <li>Copy the link.</li>
            <li>
              In OBS, under Sources, press + and choose <b>Browser</b>.
            </li>
            <li>Paste the link as the URL. Set the width to 1920 and the height to 1080.</li>
            <li>Keep it above the camera in the list of sources.</li>
          </ol>
        )}
      </div>
      <div className="setting-control">
        <button className={on ? "" : "primary"} onClick={() => save({ on: !on })}>
          {on ? "Turn off" : "Turn on"}
        </button>
        {obs.url && (
          <>
            <input aria-label="OBS link" readOnly value={obs.url} onFocus={(e) => e.currentTarget.select()} />
            <button
              onClick={() =>
                run(async () => {
                  await navigator.clipboard.writeText(obs.url!);
                  setCopied(true);
                })
              }
            >
              {copied ? "Copied" : "Copy link"}
            </button>
            <select
              aria-label="Where the words appear in OBS"
              value={obs.layout}
              onChange={(e) => save({ layout: e.currentTarget.value as Obs["layout"] })}
            >
              <option value="bottom">Along the bottom</option>
              <option value="full">Across the whole picture</option>
            </select>
            <select
              aria-label="Display shown in OBS"
              value={obs.slot}
              onChange={(e) => save({ slot: Number(e.currentTarget.value) })}
            >
              <option value={0}>The active display</option>
              {[1, 2, 3, 4, 5].map((n) => (
                <option key={n} value={n}>
                  Display {n}
                </option>
              ))}
            </select>
            <p className="hint" role="status">
              {obs.connected ? "The link is open in OBS." : "Waiting for OBS to open the link."}
            </p>
          </>
        )}
      </div>
    </div>
  );
}
