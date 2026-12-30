import { useCallback, useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  displayApi,
  onDisplayUpdate,
  type DisplayProfile,
  type MonitorInfo,
  type SlotView,
} from "./api";
import { BIBLE_VERSIONS } from "../library/types";
import DeleteButton from "../DeleteButton";
import PageError from "../PageError";
import Icon from "../Icon";
import Popover from "../Popover";
import ContentPicker, { type PickerKind } from "./ContentPicker";
import LyricLines from "./LyricLines";
import LookPanel from "./LookPanel";
import StagePreview, { isEmpty, slotLabel } from "./StagePreview";
import "./displays.css";

type Side = "show" | "screen" | "look";
type Run = (fn: () => Promise<unknown>) => Promise<void>;

const MODES = [
  ["auto", "Auto", "Automatic listening may change this display."],
  ["manual", "Manual", "Only you change this display."],
  ["lock", "Lock", "Keeps what it shows, whatever is heard."],
] as const;

function status(v: SlotView) {
  if (v.degraded) return "Monitor missing";
  if (!v.windowOpen) return "Closed";
  return v.blank || isEmpty(v) ? "Open, blank" : "On screen";
}

/**
 * DISPLAYS — setting up the five outputs. Every display is previewed on the
 * left; the side panel holds the settings of the one selected. Selecting is
 * local: it does not change the active display, which hotkeys, Live Service
 * and viewers' phones follow.
 */
export default function DisplaysPage() {
  const [slots, setSlots] = useState<SlotView[]>([]);
  const [monitors, setMonitors] = useState<MonitorInfo[]>([]);
  const [selected, setSelected] = useState<number | null>(null);
  const [side, setSide] = useState<Side>("show");
  const [picker, setPicker] = useState<PickerKind | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(() => {
    const fail = (e: unknown) => setError(String(e));
    displayApi.slots().then(setSlots).catch(fail);
    displayApi.monitors().then(setMonitors).catch(fail);
  }, []);

  useEffect(() => {
    refresh();
    const sub = onDisplayUpdate(refresh);
    return () => {
      sub.then((off) => off());
    };
  }, [refresh]);

  const run: Run = useCallback(
    async (fn) => {
      setError(null);
      try {
        await fn();
        refresh();
      } catch (e) {
        setError(String(e));
      }
    },
    [refresh],
  );

  const view =
    slots.find((s) => s.slot === selected) ?? slots.find((s) => s.active) ?? slots[0];

  return (
    <div className="page displays">
      <header className="page-bar">
        <h1>Displays</h1>
        <Layouts run={run} />
      </header>

      <PageError error={error} onDismiss={() => setError(null)} />

      <div className="page-body">
        <div className="display-grid">
          {slots.map((s) => (
            <DisplayCard
              key={s.slot}
              view={s}
              monitors={monitors}
              selected={s === view}
              onSelect={() => setSelected(s.slot)}
              run={run}
            />
          ))}
        </div>

        {view && (
          <aside className="side" aria-label={`Display ${view.slot} settings`}>
            <div className="side-title">
              <h2>Display {view.slot}</h2>
              {view.active ? (
                <span className="live-text">Active</span>
              ) : (
                <button onClick={() => run(() => displayApi.setActive(view.slot))}>
                  Make active
                </button>
              )}
            </div>
            <div className="side-tabs" role="group" aria-label="Settings">
              {(
                [
                  ["show", "Show"],
                  ["screen", "Screen"],
                  ["look", "Look"],
                ] as [Side, string][]
              ).map(([id, label]) => (
                <button key={id} aria-pressed={side === id} onClick={() => setSide(id)}>
                  {label}
                </button>
              ))}
            </div>
            <div className="side-body">
              {side === "show" && (
                <ShowPanel view={view} slots={slots} run={run} onPick={setPicker} />
              )}
              {side === "screen" && <ScreenPanel view={view} monitors={monitors} run={run} />}
              {side === "look" && <LookPanel key={view.slot} view={view} run={run} />}
            </div>
          </aside>
        )}
      </div>

      {picker && view && (
        <ContentPicker
          kind={picker}
          slot={view.slot}
          onClose={() => setPicker(null)}
          onPicked={() => {
            setPicker(null);
            refresh();
          }}
        />
      )}
    </div>
  );
}

/** Saved monitor and control choices for all five displays. */
function Layouts({ run }: { run: Run }) {
  const [layouts, setLayouts] = useState<DisplayProfile[]>([]);
  const [name, setName] = useState("");
  const load = () => displayApi.profiles().then(setLayouts);

  return (
    <Popover className="layouts" label="Saved layouts" onOpen={() => run(load)}>
      {(close) => (
        <>
          <p className="hint">
            A layout remembers each display’s monitor and look, whether it is on Auto, Manual or
            Lock, and which displays show the same thing.
          </p>
          {layouts.map((l) => (
            <div key={l.name} className="layout-row">
              <span>{l.name}</span>
              <button
                onClick={() => {
                  close();
                  run(() => displayApi.applyProfile(l.name));
                }}
              >
                Use
              </button>
              <DeleteButton
                onDelete={() => run(() => displayApi.deleteProfile(l.name).then(load))}
              />
            </div>
          ))}
          <form
            className="row"
            onSubmit={(e) => {
              e.preventDefault();
              if (name.trim())
                run(async () => {
                  await displayApi.saveProfile(name.trim());
                  setName("");
                  await load();
                });
            }}
          >
            <input
              aria-label="Layout name"
              placeholder="Name this layout"
              value={name}
              onChange={(e) => setName(e.currentTarget.value)}
            />
            <button disabled={!name.trim()}>Save</button>
          </form>
        </>
      )}
    </Popover>
  );
}

function DisplayCard({
  view,
  monitors,
  selected,
  onSelect,
  run,
}: {
  view: SlotView;
  monitors: MonitorInfo[];
  selected: boolean;
  onSelect: () => void;
  run: Run;
}) {
  const [opening, setOpening] = useState(false);
  const { slot } = view;
  const monitor =
    monitors.find((m) => m.name === view.monitor) ?? monitors.find((m) => m.isPrimary);
  const empty = isEmpty(view);
  const onScreen = view.windowOpen && !view.blank && !empty;

  async function toggleOutput() {
    onSelect();
    setOpening(true);
    await run(() => (view.windowOpen ? displayApi.closeOutput(slot) : displayApi.openOutput(slot)));
    setOpening(false);
  }

  return (
    <section className={"display-card" + (selected ? " selected" : "")}>
      <button className="card-select" aria-pressed={selected} onClick={onSelect}>
        <span className="card-head">
          <b>{slot}</b>
          <span className="card-label">{slotLabel(view)}</span>
          <span className={onScreen ? "live-text" : view.degraded ? "warn-text" : "hint"}>
            {[view.active && "Active", view.follow && `${view.speaker ? "Speaker’s view of" : "Same as"} ${view.follow}`, status(view)]
              .filter(Boolean)
              .map((s, i) => (i ? String(s).toLowerCase() : s))
              .join(", ")}
          </span>
        </span>
        <StagePreview view={view} aspect={monitor ? monitor.width / monitor.height : 16 / 9} />
      </button>
      <div className="card-controls">
        <button
          className={selected && !view.windowOpen ? "primary" : ""}
          disabled={opening}
          onClick={toggleOutput}
        >
          {view.windowOpen ? "Close output" : opening ? "Opening…" : "Open output"}
        </button>
        <button
          aria-label={`Previous on display ${slot}`}
          title="Previous"
          disabled={view.blank || empty}
          onClick={() => run(() => displayApi.step(slot, -1))}
        >
          <Icon name="prev" />
        </button>
        <button
          aria-label={`Next on display ${slot}`}
          title="Next"
          disabled={!view.content.hasNext}
          onClick={() => run(() => displayApi.step(slot, 1))}
        >
          <Icon name="next" />
        </button>
        <button
          aria-label={`${view.blank ? "Bring back" : "Blank"} display ${slot}`}
          title={view.blank ? "Bring back" : "Blank"}
          aria-pressed={view.blank}
          onClick={() => run(() => displayApi.setBlank(slot, !view.blank))}
        >
          <Icon name="blank" />
        </button>
      </div>
    </section>
  );
}

function ShowPanel({
  view,
  slots,
  run,
  onPick,
}: {
  view: SlotView;
  slots: SlotView[];
  run: Run;
  onPick: (kind: PickerKind) => void;
}) {
  const pickMedia = () =>
    run(async () => {
      const path = await open({
        multiple: false,
        filters: [
          {
            name: "Media",
            extensions: ["png", "jpg", "jpeg", "gif", "webp", "mp4", "webm", "mov"],
          },
        ],
      });
      if (typeof path !== "string") return;
      const isVideo = /\.(mp4|webm|mov)$/i.test(path);
      await displayApi.setMedia(view.slot, {
        title: path.split(/[\\/]/).pop(),
        [isVideo ? "videoPath" : "imagePath"]: path,
      });
    });

  // Displays that already copy another are left out: they lead to the same one.
  const leaders = slots.filter((s) => s.slot !== view.slot && !s.follow);
  const source = (
    <label>
      What it shows
      <select
        value={view.follow ? `${view.speaker ? "speaker" : "same"}-${view.follow}` : ""}
        onChange={(e) => {
          const [how, leader] = e.currentTarget.value.split("-");
          run(() => displayApi.setFollow(view.slot, Number(leader) || null, how === "speaker"));
        }}
      >
        <option value="">Its own content</option>
        {leaders.map((s) => (
          <option key={s.slot} value={`same-${s.slot}`}>
            Same as display {s.slot}
          </option>
        ))}
        {leaders.map((s) => (
          <option key={s.slot} value={`speaker-${s.slot}`}>
            Speaker’s view of display {s.slot}
          </option>
        ))}
      </select>
      {view.follow && (
        <span className="hint">
          {view.speaker &&
            "For a screen the preacher can see: the text on display, what comes next and a clock. "}
          Changing what is on either display changes both, including Next, Previous and Blank. This
          one keeps its own monitor and look.
        </span>
      )}
    </label>
  );
  if (view.follow) return <div className="fields">{source}</div>;

  return (
    <div className="fields">
      {source}
      <div className="pick-grid">
        <button onClick={() => onPick("scripture")}>Scripture…</button>
        <button onClick={() => onPick("lyrics")}>Song or hymn…</button>
        <button onClick={() => onPick("slide")}>Slide…</button>
        <button onClick={pickMedia}>Picture or video…</button>
      </div>
      <label>
        Second Bible version, side by side
        <select
          value={view.pairVersion ?? ""}
          onChange={(e) => {
            const version = e.currentTarget.value || null;
            run(() => displayApi.setPair(view.slot, version));
          }}
        >
          <option value="">Off</option>
          {BIBLE_VERSIONS.map((v) => (
            <option key={v.code} value={v.code}>
              {v.name}
            </option>
          ))}
        </select>
      </label>
      <label>
        Songs and hymns
        <LyricLines view={view} run={run} />
        <span className="hint">
          Long verses are easier to read a few lines at a time. Next brings the following lines,
          then the next part.
        </span>
      </label>
      <label>
        Move to the next verse by itself
        <select
          value={String(view.autoAdvanceMs ?? 0)}
          onChange={(e) => {
            const seconds = Number(e.currentTarget.value) / 1000;
            run(() => displayApi.setAutoAdvance(view.slot, seconds));
          }}
        >
          <option value="0">Off</option>
          <option value="5000">Every 5 seconds</option>
          <option value="10000">Every 10 seconds</option>
          <option value="15000">Every 15 seconds</option>
          <option value="30000">Every 30 seconds</option>
        </select>
        <span className="hint">
          Runs while the output is open. Stops when blank or at the end of the passage.
        </span>
      </label>
    </div>
  );
}

function ScreenPanel({
  view,
  monitors,
  run,
}: {
  view: SlotView;
  monitors: MonitorInfo[];
  run: Run;
}) {
  return (
    <div className="fields">
      <label>
        Monitor or projector
        <select
          value={view.monitor ?? ""}
          onChange={(e) => {
            const name = e.currentTarget.value || null;
            run(() => displayApi.setMonitor(view.slot, name));
          }}
        >
          <option value="">Main screen</option>
          {view.monitor && !monitors.some((m) => m.name === view.monitor) && (
            <option value={view.monitor}>{view.monitor} (not connected)</option>
          )}
          {monitors.map((m) => (
            <option key={m.name} value={m.name}>
              {m.name} {m.isPrimary ? "(main)" : ""} {m.width}×{m.height}
            </option>
          ))}
        </select>
        {monitors.length === 1 && (
          <span className="hint">
            Only one screen is connected. Opening the output covers this window; press Esc to close
            it.
          </span>
        )}
      </label>
      {view.windowOpen && monitors.length > 1 && (
        <button onClick={() => run(() => displayApi.moveToNextMonitor(view.slot))}>
          Move to next screen
        </button>
      )}
      <div className="field">
        Who can change it
        <div className="segmented" role="group" aria-label="Who can change it">
          {MODES.map(([id, label]) => (
            <button
              key={id}
              aria-pressed={view.mode === id}
              onClick={() => run(() => displayApi.setMode(view.slot, id))}
            >
              {label}
            </button>
          ))}
        </div>
        <span className="hint">
          {MODES.find(([id]) => id === view.mode)?.[2]}
          {view.follow && ` Shared with display ${view.follow}.`}
        </span>
      </div>
      <p className="hint">
        {view.active
          ? "This is the active display. Hotkeys and Live Service control it."
          : "Make a display active to control it with hotkeys and from Live Service."}
      </p>
    </div>
  );
}
