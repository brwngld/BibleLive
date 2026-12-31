import { useCallback, useEffect, useRef, useState } from "react";
import { queueApi, serviceApi, type QueueEntry, type SessionMeta } from "./api";
import * as lib from "../library/api";
import { firstPart, groupByBook, hasNumber, placeOfHit } from "../library/songs";
import Snippet from "../library/Snippet";
import type { ContentSummary, SearchHit } from "../library/types";
import { voiceApi } from "../voice/api";
import HeardList from "../voice/HeardList";
import ListenMode from "../voice/ListenMode";
import { useSuggestions } from "../voice/useSuggestions";
import LyricLines from "../display/LyricLines";
import { displayApi, onDisplayUpdate, partForKey, partKeys, type MonitorInfo, type SlotView } from "../display/api";
import Announce from "./Announce";
import Icon from "../Icon";
import PageError from "../PageError";
import PhoneAccess from "./PhoneAccess";
import ServiceLog from "./ServiceLog";
import StagePreview, { isEmpty, slotLabel } from "../display/StagePreview";
import "./live.css";

type Side = "cues" | "announce" | "phones" | "log";

function elapsedSince(startedAt: string) {
  const secs = Math.max(0, Math.floor((Date.now() - new Date(startedAt).getTime()) / 1000));
  const two = (n: number) => String(n).padStart(2, "0");
  const h = Math.floor(secs / 3600);
  const rest = `${two(Math.floor((secs % 3600) / 60))}:${two(secs % 60)}`;
  return h > 0 ? `${h}:${rest}` : rest;
}

function ServiceClock({ startedAt }: { startedAt: string }) {
  const [now, setNow] = useState(() => elapsedSince(startedAt));
  useEffect(() => {
    const tick = () => setNow(elapsedSince(startedAt));
    tick();
    const t = window.setInterval(tick, 1000);
    return () => window.clearInterval(t);
  }, [startedAt]);
  return <span className="clock">{now}</span>;
}

/**
 * LIVE SERVICE — the operator's control room. The left side is the active
 * display and the controls for it; everything that can go onto it (heard
 * scripture, the planned queue) waits on the right. Both always act on the
 * active display, so there is one answer to "where will this appear?".
 */
export default function LivePage() {
  const [session, setSession] = useState<SessionMeta | null>(null);
  const [name, setName] = useState("");
  const [side, setSide] = useState<Side>("cues");
  const [error, setError] = useState<string | null>(null);

  const [slots, setSlots] = useState<SlotView[]>([]);
  const [slotsVersion, setSlotsVersion] = useState(0);
  const [monitors, setMonitors] = useState<MonitorInfo[]>([]);
  const [opening, setOpening] = useState(false);

  const [listening, setListening] = useState(false);

  const [queue, setQueue] = useState<QueueEntry[]>([]);
  const [reference, setReference] = useState("");
  const [songs, setSongs] = useState<SearchHit[]>([]);
  const [library, setLibrary] = useState<ContentSummary[]>([]);

  const fail = useCallback((e: unknown) => setError(String(e)), []);
  const refreshSlots = useCallback(() => {
    displayApi
      .slots()
      .then((s) => {
        setSlots(s);
        setSlotsVersion((v) => v + 1);
      })
      .catch(fail);
  }, [fail]);
  const refreshQueue = useCallback(() => {
    queueApi.list().then(setQueue).catch(fail);
  }, [fail]);

  const run = useCallback(
    async (fn: () => Promise<unknown>) => {
      setError(null);
      try {
        await fn();
      } catch (e) {
        fail(e);
      }
    },
    [fail],
  );
  const heard = useSuggestions(run);
  const { pending } = heard;

  useEffect(() => {
    serviceApi.current().then(setSession).catch(fail);
    displayApi.monitors().then(setMonitors).catch(fail);
    voiceApi.listeningStatus().then(setListening).catch(fail);
    refreshSlots();
    refreshQueue();
    Promise.all(["slide", "hymn", "song"].map((itemType) => lib.listContent({ itemType })))
      .then((lists) => setLibrary(lists.flat()))
      .catch(fail);

    const subscriptions = [
      onDisplayUpdate(refreshSlots),
    ];
    return () => subscriptions.forEach((s) => s.then((off) => off()));
  }, [refreshSlots, refreshQueue, fail]);

  const active = slots.find((s) => s.active);
  const slot = active?.slot ?? 1;
  const monitor =
    monitors.find((m) => m.name === active?.monitor) ?? monitors.find((m) => m.isPrimary);
  const aspect = monitor ? monitor.width / monitor.height : 16 / 9;
  const parts = active?.parts ?? [];
  const keys = partKeys(parts);

  // Keys for the operator's free hand, unless something is being typed.
  const onKey = useRef<(e: KeyboardEvent) => void>(() => {});
  onKey.current = (e) => {
    const at = e.target as HTMLElement;
    if (!active || at.closest("input, select, textarea, .modal-backdrop") || document.querySelector(".modal-backdrop")) return;
    const part = partForKey(e, active.parts);
    const step = e.ctrlKey || e.altKey || e.metaKey ? 0 : ({ ArrowRight: 1, ArrowLeft: -1 } as Record<string, number>)[e.key] ?? 0;
    if (part) run(() => displayApi.jump(slot, part.key));
    else if (step === 1 ? active.content.hasNext : step && !active.blank) run(() => displayApi.step(slot, step));
    else return;
    e.preventDefault();
  };
  useEffect(() => {
    const listener = (e: KeyboardEvent) => onKey.current(e);
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, []);

  const allBlank = slots.length > 0 && slots.every((s) => s.blank);
  const startService = () =>
    run(async () => {
      setSession(await serviceApi.start(name));
      setName("");
    });

  const changeQueue = (fn: () => Promise<unknown>) => run(() => fn().then(refreshQueue));

  // Words of a song find it while they are typed; "John 3:16" is no song.
  useEffect(() => {
    const text = reference.trim();
    if (text.length < 4 || /\d\s*[:.]\s*\d/.test(text)) {
      setSongs([]);
      return;
    }
    let current = true;
    const t = window.setTimeout(() => {
      lib.findSongs(text, 4).then((r) => current && setSongs(r)).catch(fail);
    }, 200);
    return () => {
      current = false;
      window.clearTimeout(t);
    };
  }, [reference, fail]);

  const addReference = () => {
    const text = reference.trim();
    // "MHB 427", or a whole title.
    const song = library.find((i) => hasNumber(i, text) || i.title.toLowerCase() === text.toLowerCase());
    if (song) {
      addItem(song.id);
      setReference("");
    } else if (text)
      changeQueue(async () => {
        // Looked up again: the list may still be for what was typed before.
        const [best] = /\d/.test(text) ? [] : await lib.findSongs(text, 1);
        if ((best?.score ?? 0) >= 0.75) await queueSong(best.itemId);
        else await queueApi.addReference(text);
        setReference("");
      });
  };

  const queueSong = async (id: string) => {
    const full = await lib.getContent(id);
    await queueApi.addItem({
      itemId: id,
      ...firstPart(full),
      title: full.title,
      kind: full.itemType === "slide" ? "slide" : "lyrics",
    });
  };
  const addItem = (id: string) => changeQueue(() => queueSong(id));

  const others = (name: string, type: string) => ({
    name,
    items: library
      .filter((i) => i.itemType === type && !i.hymnals.length)
      .map((i) => ({ id: i.id, label: i.title })),
  });
  const groups = [
    others("Slides", "slide"),
    others("Songs", "song"),
    others("Hymns", "hymn"),
    ...groupByBook(library).map((b) => ({
      name: b.book,
      items: b.songs.map((s) => ({ id: s.item.id, label: `${s.number} ${s.item.title}`.trim() })),
    })),
  ].filter((g) => g.items.length);

  return (
    <div className="page live">
      <header className="page-bar">
        {session ? (
          <>
            <h1>{session.name}</h1>
            <ServiceClock startedAt={session.startedAt} />
            <button
              onClick={() =>
                run(async () => {
                  await serviceApi.end();
                  setSession(null);
                })
              }
            >
              End service
            </button>
          </>
        ) : (
          <>
            <input
              aria-label="Service name"
              placeholder="Service name, such as Sunday Morning"
              value={name}
              onChange={(e) => setName(e.currentTarget.value)}
              onKeyDown={(e) => e.key === "Enter" && startService()}
            />
            <button onClick={startService}>Start service</button>
          </>
        )}
        <button
          className={"blank-all" + (allBlank ? "" : " danger")}
          onClick={() => run(() => serviceApi.blankAll(!allBlank).then(refreshSlots))}
        >
          {allBlank ? "Restore all displays" : "Blank all displays"}
        </button>
      </header>

      <PageError error={error} onDismiss={() => setError(null)} />

      <div className="page-body">
        <section className="stage" aria-label={`Display ${slot}`}>
          <div className="slot-tabs" role="group" aria-label="Active display">
            {slots.map((s) => (
              <button
                key={s.slot}
                aria-pressed={s.active}
                title={`Ctrl+Alt+${s.slot}`}
                onClick={() => run(() => displayApi.setActive(s.slot).then(refreshSlots))}
              >
                <b>{s.slot}</b>
                <span>{s.blank && !isEmpty(s) ? "Blank" : slotLabel(s)}</span>
                {s.windowOpen && <i title="Output is open" />}
              </button>
            ))}
          </div>

          {active && <StagePreview view={active} aspect={aspect} />}

          {active && (
            <div className="stage-status">
              <span className={active.windowOpen && !active.blank && !isEmpty(active) ? "live-text" : ""}>
                {!active.windowOpen
                  ? "Output closed, so this is only a preview"
                  : active.blank || isEmpty(active)
                    ? "Output open, screen is blank"
                    : "On screen now"}
                {active.degraded && ". Its monitor is missing, so it is on the main screen"}
              </span>
              <span>{!isEmpty(active) && active.content.page}</span>
              <button
                disabled={opening}
                onClick={() =>
                  run(async () => {
                    setOpening(true);
                    try {
                      await (active.windowOpen
                        ? displayApi.closeOutput(slot)
                        : displayApi.openOutput(slot));
                    } finally {
                      setOpening(false);
                    }
                    refreshSlots();
                  })
                }
              >
                <Icon name="screen" />
                {opening ? "Opening…" : active.windowOpen ? "Close output" : "Open output"}
              </button>
            </div>
          )}

          {active && parts.length > 1 && (
            <div className="parts">
              <div className="part-list" role="group" aria-label="Go to a part">
                {parts.map((p, i) => (
                  <button
                    key={p.key}
                    aria-pressed={p.current}
                    aria-label={p.label}
                    title={keys[i] && `Press ${keys[i]}`}
                    onClick={() => run(() => displayApi.jump(slot, p.key))}
                  >
                    {p.label}
                    {keys[i] && <kbd>{keys[i]}</kbd>}
                  </button>
                ))}
              </div>
              {(active.content.kind === "lyrics" || active.blank) && <LyricLines view={active} run={run} />}
            </div>
          )}

          <div className="transport">
            <button
              disabled={!active || active.blank || isEmpty(active)}
              title="Ctrl+Alt+Left"
              onClick={() => run(() => displayApi.step(slot, -1))}
            >
              <Icon name="prev" /> Previous
            </button>
            <button
              className="primary"
              disabled={!active?.content.hasNext}
              title="Ctrl+Alt+Right"
              onClick={() => run(() => displayApi.step(slot, 1))}
            >
              Next <Icon name="next" />
            </button>
            <button
              aria-pressed={active?.blank ?? false}
              disabled={!active}
              title="Ctrl+Alt+B"
              onClick={() => run(() => displayApi.setBlank(slot, !active?.blank))}
            >
              <Icon name="blank" /> {active?.blank ? "Bring back" : "Blank"}
            </button>
          </div>
        </section>

        <aside className="side">
          <div className="side-tabs" role="group" aria-label="Tools">
            {(
              [
                ["cues", pending.length ? `Cues (${pending.length})` : "Cues"],
                ["announce", "Announce"],
                ["phones", "Phones"],
                ["log", "Log"],
              ] as [Side, string][]
            ).map(([id, label]) => (
              <button key={id} aria-pressed={side === id} onClick={() => setSide(id)}>
                {label}
              </button>
            ))}
          </div>

          <div className="side-body">
            {side === "announce" && <Announce activeSlot={slot} run={run} />}
            {side === "phones" && <PhoneAccess />}
            {side === "log" && (
              <ServiceLog session={session} version={slotsVersion} onError={fail} />
            )}
            {side === "cues" && (
              <>
                <div className="side-head">
                  <h2>Heard</h2>
                  <button
                    className={listening ? "listening" : ""}
                    aria-pressed={listening}
                    onClick={() =>
                      run(async () => {
                        await (listening ? voiceApi.stop() : voiceApi.start());
                        setListening(!listening);
                      })
                    }
                  >
                    <Icon name="mic" /> {listening ? "Stop listening" : "Listen"}
                  </button>
                </div>
                <ListenMode run={run} />
                <HeardList {...heard} pending={pending.slice(0, 5)} slot={slot} run={run} />
                {pending.length === 0 && heard.undoable.length === 0 && (
                  <p className="hint">
                    {listening
                      ? "Listening. Scripture that is read and songs that are sung will appear here."
                      : "Press Listen to catch scripture as it is read and songs as they are sung."}
                  </p>
                )}

                <div className="side-head">
                  <h2>Queue</h2>
                  {queue.length > 0 && (
                    <button onClick={() => changeQueue(queueApi.clear)}>Clear</button>
                  )}
                </div>
                <form
                  className="row"
                  onSubmit={(e) => {
                    e.preventDefault();
                    addReference();
                  }}
                >
                  <input
                    aria-label="Scripture reference, hymn number or words of a song"
                    placeholder="John 3:16, hymn number or song words"
                    value={reference}
                    onChange={(e) => setReference(e.currentTarget.value)}
                  />
                  <button disabled={!reference.trim()}>
                    <Icon name="plus" /> Add
                  </button>
                </form>
                {songs.length > 0 && (
                  <ul className="song-matches" aria-label="Songs with these words">
                    {songs.map((h) => (
                      <li key={h.itemId}>
                        <div className="queue-text">
                          <b>{h.score === undefined ? h.sectionLabel : h.itemTitle}</b>
                          <span className="hint">{h.score === undefined ? h.itemTitle : placeOfHit(h)}</span>
                          <Snippet text={h.snippet} />
                        </div>
                        <button
                          onClick={() => {
                            addItem(h.itemId);
                            setReference("");
                          }}
                        >
                          Add
                        </button>
                        <button
                          onClick={() =>
                            run(async () => {
                              await displayApi.setSection(slot, h.itemId, h.sectionKey);
                              setReference("");
                            })
                          }
                        >
                          Show
                        </button>
                      </li>
                    ))}
                  </ul>
                )}
                <select
                  className="add-item"
                  aria-label="Add a song or slide"
                  value=""
                  onChange={(e) => addItem(e.currentTarget.value)}
                >
                  <option value="">Add a song or slide…</option>
                  {groups.map((g) => (
                    <optgroup key={g.name} label={g.name}>
                      {g.items.map((i) => (
                        <option key={i.id} value={i.id}>
                          {i.label}
                        </option>
                      ))}
                    </optgroup>
                  ))}
                </select>
                <ol className="queue">
                  {queue.map((q, i) => (
                    <li key={q.id}>
                      <div className="queue-text">
                        <b>{q.kind === "scripture" ? q.label : q.title}</b>
                        <span className="hint">{q.kind === "scripture" ? q.title : q.label}</span>
                      </div>
                      <button
                        className="quiet"
                        aria-label={`Move ${q.label} up`}
                        disabled={i === 0}
                        onClick={() => changeQueue(() => queueApi.move(q.id, -1))}
                      >
                        <Icon name="up" />
                      </button>
                      <button
                        className="quiet"
                        aria-label={`Move ${q.label} down`}
                        disabled={i === queue.length - 1}
                        onClick={() => changeQueue(() => queueApi.move(q.id, 1))}
                      >
                        <Icon name="down" />
                      </button>
                      <button
                        className="quiet"
                        aria-label={`Remove ${q.label}`}
                        onClick={() => changeQueue(() => queueApi.remove(q.id))}
                      >
                        <Icon name="close" />
                      </button>
                      <button onClick={() => changeQueue(() => queueApi.show(q.id, slot))}>
                        Show
                      </button>
                    </li>
                  ))}
                </ol>
                {queue.length === 0 && (
                  <p className="hint">Line up readings, songs and slides before the service.</p>
                )}
              </>
            )}
          </div>
        </aside>
      </div>
    </div>
  );
}
