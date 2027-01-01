import { useCallback, useEffect, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  ANIMATIONS,
  readerAnimation,
  setReaderAnimation,
  type ReaderAnimation,
} from "../library/animation";
import type { MenuAction } from "../menu/Sidebar";
import PageError from "../PageError";
import { AutoTarget } from "../voice/ListenMode";
import {
  voiceApi,
  type AudioDeviceInfo,
  type AudioTestResult,
  type OnlineStatus,
  type VoiceConfig,
} from "../voice/api";
import ObsLink from "./ObsLink";
import "./settings.css";

const SECTIONS = [
  ["sound", "Sound and speech"],
  ["test", "Microphone test"],
  ["displays", "Displays"],
  ["library", "Library"],
  ["data", "Your data"],
  ["about", "About"],
] as const;
export type SettingsSection = (typeof SECTIONS)[number][0];

type Run = (fn: () => Promise<unknown>) => Promise<void>;

const MODEL_URL = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/";

/** One setting: what it is on the left, its control on the right. */
function Setting({ name, hint, children }: { name: string; hint?: ReactNode; children?: ReactNode }) {
  return (
    <div className="setting">
      <div>
        <h3>{name}</h3>
        {hint && <p className="hint">{hint}</p>}
      </div>
      <div className="setting-control">{children}</div>
    </div>
  );
}

/** SETTINGS: things you set once. What changes during a service stays on the
 *  page where it is used. */
export default function SettingsPage({
  section,
  onAction,
}: {
  section: SettingsSection;
  onAction: (a: MenuAction) => void;
}) {
  const [error, setError] = useState<string | null>(null);
  const run = useCallback<Run>(async (fn) => {
    setError(null);
    try {
      await fn();
    } catch (e) {
      setError(String(e));
    }
  }, []);

  return (
    <div className="page settings">
      <header className="page-bar">
        <h1>Settings</h1>
      </header>
      <PageError error={error} onDismiss={() => setError(null)} />
      <div className="page-body">
        <nav aria-label="Settings">
          {SECTIONS.map(([id, label]) => (
            <button
              key={id}
              aria-current={section === id ? "true" : undefined}
              onClick={() => onAction({ kind: "go", tab: "settings", section: id })}
            >
              {label}
            </button>
          ))}
        </nav>
        <div className="settings-body">
          <h2>{SECTIONS.find(([id]) => id === section)?.[1]}</h2>
          {section === "sound" && (
            <>
              <Sound run={run} />
              <TwiListening run={run} />
            </>
          )}
          {section === "test" && <MicTest run={run} />}
          {section === "displays" && (
            <>
              <Setting
                name="Automatic mode shows on"
                hint="Where sure matches appear by themselves. A locked display is never changed."
              >
                <AutoTarget run={run} />
              </Setting>
              <Setting
                name="Fonts, colours and backgrounds"
                hint="Each display has its own look, under Look on the Displays page."
              >
                <button onClick={() => onAction({ kind: "go", tab: "displays" })}>Open Displays</button>
              </Setting>
              <ObsLink run={run} />
            </>
          )}
          {section === "library" && (
            <>
              <ChurchLicence run={run} />
              <Reader />
            </>
          )}
          {section === "data" && (
            <>
              <Setting
                name="Back up"
                hint="Saves your library, slides, settings and service history to one file. Do this before reinstalling or moving to another computer."
              >
                <button onClick={() => onAction({ kind: "backup" })}>Back up…</button>
              </Setting>
              <Setting
                name="Restore"
                hint="Replaces everything in the app with a backup. You are asked to confirm first."
              >
                <button onClick={() => onAction({ kind: "restore" })}>Restore…</button>
              </Setting>
              <Setting name="Data folder" hint="Where the app keeps its files: %APPDATA%\BibleLive">
                <button onClick={() => run(() => invoke("open_data_folder"))}>Open folder</button>
              </Setting>
            </>
          )}
          {section === "about" && <About run={run} onAction={onAction} />}
        </div>
      </div>
    </div>
  );
}

function Sound({ run }: { run: Run }) {
  const [config, setConfig] = useState<VoiceConfig | null>(null);
  const [devices, setDevices] = useState<AudioDeviceInfo[]>([]);
  const [model, setModel] = useState("tiny");

  const scan = useCallback(() => run(async () => setDevices(await voiceApi.listDevices())), [run]);
  useEffect(() => {
    scan();
    run(async () => setConfig(await voiceApi.getConfig()));
    run(async () => setModel(await voiceApi.sttModel()));
  }, [run, scan]);

  if (!config) return null;

  /** Shows the change at once and takes it back if it could not be saved. */
  const save = (patch: Partial<VoiceConfig>) =>
    run(async () => {
      const next = { ...config, ...patch };
      setConfig(next);
      try {
        await voiceApi.setConfig(next);
      } catch (e) {
        setConfig(config);
        throw e;
      }
    });

  const missing =
    config.device && devices.length > 0 && !devices.some((d) => d.name === config.device);

  return (
    <>
      <Setting
        name="Microphone or line in"
        hint={
          missing ? (
            <span className="warn-text">
              {config.device} is not connected. The system default is used until you choose another.
            </span>
          ) : (
            "The sound the app listens to."
          )
        }
      >
        <select
          aria-label="Microphone or line in"
          value={config.device ?? ""}
          onFocus={scan}
          onChange={(e) => save({ device: e.currentTarget.value || null })}
        >
          <option value="">System default</option>
          {missing && <option value={config.device!}>{config.device} (not connected)</option>}
          {devices.map((d) => (
            <option key={d.name} value={d.name}>
              {d.name}
              {d.isDefault ? " (default)" : ""}
            </option>
          ))}
        </select>
        <button onClick={scan}>Look again for devices</button>
      </Setting>
      <Setting
        name="What it carries"
        hint="Speech only is one microphone or a mixer's aux output. Mixed is the full church sound, with music."
      >
        <select
          aria-label="What it carries"
          value={config.contentType}
          onChange={(e) => save({ contentType: e.currentTarget.value as VoiceConfig["contentType"] })}
        >
          <option value="speech">Speech only</option>
          <option value="mixed">Mixed church sound</option>
        </select>
      </Setting>
      <Setting
        name="Sensitivity"
        hint="Move right if quiet speech is missed, left if background noise is picked up. The app also adapts to the room."
      >
        {/* The stored value is the quietest level that counts as speech, so a
            higher sensitivity means a lower threshold. */}
        <input
          type="range"
          aria-label="Sensitivity"
          min="1"
          max="50"
          value={51 - Math.round(config.vadThreshold * 1000)}
          onChange={(e) => save({ vadThreshold: (51 - Number(e.currentTarget.value)) / 1000 })}
        />
      </Setting>
      <Setting
        name="Speech model"
        hint={
          <>
            Larger models understand more but need a faster computer. For Small or Medium, download
            the file first and save it in %APPDATA%\BibleLive\models:{" "}
            <a href={MODEL_URL + "ggml-small.en.bin"} target="_blank" rel="noreferrer">
              Small
            </a>
            ,{" "}
            <a href={MODEL_URL + "ggml-medium.en.bin"} target="_blank" rel="noreferrer">
              Medium
            </a>
            .
          </>
        }
      >
        <select
          aria-label="Speech model"
          value={model}
          onChange={(e) => {
            const m = e.currentTarget.value;
            run(() => voiceApi.setSttModel(m).then(() => setModel(m)));
          }}
        >
          <option value="tiny">Tiny, fastest (included)</option>
          <option value="base">Base, more accurate (included)</option>
          <option value="small">Small, 466 MB download</option>
          <option value="medium">Medium, 1.5 GB download</option>
        </select>
      </Setting>
      <Setting
        name="Live updates"
        hint="How often the words and matches refresh while someone is still speaking. Slower is easier on the computer."
      >
        <select
          aria-label="Live updates"
          value={config.partialWindowMs}
          onChange={(e) => save({ partialWindowMs: Number(e.currentTarget.value) })}
        >
          <option value="1200">Every 1.2 seconds</option>
          <option value="2000">Every 2 seconds (recommended)</option>
          <option value="3000">Every 3 seconds</option>
          <option value="4000">Every 4 seconds</option>
        </select>
      </Setting>
    </>
  );
}

/** Listening for Twi through Google's Gemini. Off unless it is turned on here. */
function TwiListening({ run }: { run: Run }) {
  const [status, setStatus] = useState<OnlineStatus | null>(null);
  const [key, setKey] = useState("");
  const [checking, setChecking] = useState(false);
  useEffect(() => {
    run(async () => setStatus(await voiceApi.online()));
  }, [run]);
  if (!status) return null;

  const saveKey = () =>
    run(async () => {
      setChecking(true);
      try {
        setStatus(await voiceApi.saveOnlineKey(key));
        setKey("");
      } finally {
        setChecking(false);
      }
    });

  return (
    <>
      <Setting
        name="Listen for Twi (online)"
        hint={
          <>
            Also finds verses named or read in Twi, or in Twi and English together. While the app
            listens, what the microphone hears is sent to Google. It needs the internet, about 150
            MB for an hour of speech, and Google may charge for it. English listening stays on this
            PC and is not affected.
          </>
        }
      >
        <select
          aria-label="Listen for Twi (online)"
          value={status.enabled ? "on" : "off"}
          disabled={!status.hasKey}
          onChange={(e) => {
            const on = e.currentTarget.value === "on";
            run(async () => setStatus(await voiceApi.setOnline(on)));
          }}
        >
          <option value="off">Off</option>
          <option value="on">On</option>
        </select>
        {!status.hasKey && <p className="hint">Save a Gemini key below to turn this on.</p>}
        {status.problem && (
          <p className="hint">
            <span className="warn-text">{status.problem}</span>
          </p>
        )}
      </Setting>
      <Setting
        name="Gemini key"
        hint={
          <>
            Your own key from{" "}
            <a href="https://aistudio.google.com/apikey" target="_blank" rel="noreferrer">
              Google AI Studio
            </a>
            . It is stored encrypted on this PC and left out of backups. With a free key, Google may
            use the sound to improve its products.
          </>
        }
      >
        {status.hasKey ? (
          <>
            <p>A key is saved.</p>
            <button onClick={() => run(async () => setStatus(await voiceApi.removeOnlineKey()))}>
              Remove key
            </button>
          </>
        ) : (
          <>
            <input
              type="password"
              aria-label="Gemini key"
              autoComplete="off"
              value={key}
              onChange={(e) => setKey(e.currentTarget.value)}
            />
            <button disabled={!key.trim() || checking} onClick={saveKey}>
              {checking ? "Checking…" : "Check and save"}
            </button>
          </>
        )}
      </Setting>
    </>
  );
}

function MicTest({ run }: { run: Run }) {
  const [busy, setBusy] = useState<"test" | "report" | null>(null);
  const [result, setResult] = useState<AudioTestResult | null>(null);
  const [report, setReport] = useState<{ text: string; copied: boolean } | null>(null);

  const during = (what: "test" | "report", fn: () => Promise<void>) =>
    run(async () => {
      setBusy(what);
      try {
        await fn();
      } finally {
        setBusy(null);
      }
    });

  return (
    <>
      <Setting name="Quick test" hint="Press the button and speak for 8 seconds.">
        <button
          className="primary"
          disabled={busy !== null}
          onClick={() =>
            during("test", async () => {
              setResult(null);
              setResult(await voiceApi.audioTest());
            })
          }
        >
          {busy === "test" ? "Speak now…" : "Test microphone"}
        </button>
      </Setting>
      {result && (
        <div className="test-result" role="status">
          <h3>
            {result.speechDetected
              ? "Speech was heard"
              : result.peakLevel > 0.005
                ? "There was sound, but no speech"
                : "Almost no sound came in"}
          </h3>
          {result.transcript && <p>“{result.transcript}”</p>}
          <p className="hint">
            Using {result.device}.
            {!result.speechDetected &&
              " Check that it is the right microphone and not muted, then speak for the whole 8 seconds."}
          </p>
        </div>
      )}
      <Setting
        name="Detailed report"
        hint="Records for 10 seconds while you speak, then lists exact measurements to send to whoever helps you."
      >
        <button
          disabled={busy !== null}
          onClick={() =>
            during("report", async () => {
              setReport(null);
              const text = JSON.stringify(await voiceApi.diagnostics(10), null, 2);
              const copied = await navigator.clipboard.writeText(text).then(
                () => true,
                () => false,
              );
              setReport({ text, copied });
            })
          }
        >
          {busy === "report" ? "Speak now…" : "Make a report"}
        </button>
      </Setting>
      {report && (
        <>
          <p className="hint" role="status">
            {report.copied
              ? "Copied, ready to paste into a message."
              : "Saved as diagnostics-report.txt in the data folder."}
          </p>
          <pre className="report">{report.text}</pre>
        </>
      )}
    </>
  );
}

/** Kept once for the church and shown with every song that needs it. */
function ChurchLicence({ run }: { run: Run }) {
  const [saved, setSaved] = useState<string | null>(null);
  const [typed, setTyped] = useState("");
  const show = (v: string) => {
    setSaved(v);
    setTyped(v);
  };
  useEffect(() => {
    run(async () => show(await invoke<string>("get_church_licence")));
  }, [run]);
  if (saved === null) return null;
  return (
    <Setting
      name="Church song licence"
      hint="Your church's licence to show songs, such as its CCLI licence number. It is added to the small line under copyrighted songs, from the next time a song is shown. Leave it empty if you have none."
    >
      <form
        className="setting-control"
        onSubmit={(e) => {
          e.preventDefault();
          run(async () => show(await invoke<string>("set_church_licence", { licence: typed })));
        }}
      >
        <input
          aria-label="Church song licence"
          placeholder="CCLI Licence 1234567"
          maxLength={80}
          value={typed}
          onChange={(e) => setTyped(e.currentTarget.value)}
        />
        <button disabled={typed.trim() === saved}>Save</button>
      </form>
    </Setting>
  );
}

function Reader() {
  const [animation, setAnimation] = useState(readerAnimation);
  return (
    <Setting name="Turning a chapter" hint="The effect when the Bible reader changes chapter.">
      <select
        aria-label="Turning a chapter"
        value={animation}
        onChange={(e) => {
          const value = e.currentTarget.value as ReaderAnimation;
          setReaderAnimation(value);
          setAnimation(value);
        }}
      >
        {ANIMATIONS.map(([id, label]) => (
          <option key={id} value={id}>
            {label}
          </option>
        ))}
      </select>
    </Setting>
  );
}

function About({ run, onAction }: { run: Run; onAction: (a: MenuAction) => void }) {
  const [about, setAbout] = useState<{ version: string; build: string } | null>(null);
  useEffect(() => {
    run(async () => setAbout(await invoke<{ version: string; build: string }>("app_status")));
  }, [run]);
  return (
    <>
      <Setting
        name="BibleLive"
        hint="Free church media assistant. Speech is recognised on this computer with whisper.cpp, without the internet."
      >
        {about && (
          <span>
            Version {about.version}
            <br />
            <span className="hint">Built {about.build}</span>
          </span>
        )}
      </Setting>
      <Setting
        name="Bibles"
        hint="KJV, ASV and WEB are in the public domain. Asante Twi and Akuapem Twi: © 1996, 2020 Biblica, Inc. Ewe: © 1988, 2006, 2020 Biblica, Inc. The Twi and Ewe Bibles are used under CC BY-SA 4.0 (creativecommons.org/licenses/by-sa/4.0), with headings and notes left out, and quotation marks without a partner hidden on screen. The originals are free at www.biblica.com and open.bible."
      />
      <Setting
        name="Fonts"
        hint="Andika, Charis SIL, Fira Sans, Gentium Book Plus, Montserrat, Noto Sans and Noto Serif come with the app under the SIL Open Font License 1.1 (openfontlicense.org). © SIL International, The Mozilla Foundation and Telefonica S.A., The Montserrat.Git Project Authors and The Noto Project Authors."
      />
      <Setting name="Keyboard shortcuts" hint="Also in the Menu at the bottom left.">
        <button onClick={() => onAction({ kind: "shortcuts" })}>Show shortcuts</button>
      </Setting>
    </>
  );
}
