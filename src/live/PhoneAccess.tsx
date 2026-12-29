import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

interface Phone {
  id: number;
  role: "admin" | "viewer";
  name: string;
  device: string;
  online: boolean;
}

interface PhoneServer {
  running: boolean;
  url: string | null;
  adminPin: string | null;
  viewerPin: string | null;
  qrSvg: string | null;
  firewallOk: boolean;
  /** Display viewers see: 1–5, or 0 = follow the active display. */
  viewSlot: number;
  phones: Phone[];
}

/** Phone access: start/stop the server, PINs, and who is connected. */
export default function PhoneAccess() {
  const [server, setServer] = useState<PhoneServer | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const running = server?.running ?? false;

  const refresh = useCallback(
    () => invoke<PhoneServer>("companion_status").then(setServer).catch(() => {}),
    [],
  );

  // Phones come and go on their own, so keep the list fresh while running.
  useEffect(() => {
    refresh();
    if (!running) return;
    const t = window.setInterval(refresh, 3000);
    return () => window.clearInterval(t);
  }, [refresh, running]);

  async function act(command: string, args?: Record<string, unknown>) {
    setBusy(true);
    setError(null);
    try {
      await invoke(command, args);
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  if (!running) {
    return (
      <section className="panel">
        <h3>Phone access</h3>
        <p className="muted">
          Let phones on the same Wi-Fi connect. Admins control the service;
          viewers only see what is on the display. Nothing to install.
        </p>
        <button className="primary" disabled={busy} onClick={() => act("start_companion")}>
          {busy ? "Starting…" : "Start phone access"}
        </button>
        {error && <div className="error">{error}</div>}
      </section>
    );
  }

  const phones = server?.phones ?? [];
  return (
    <section className="panel">
      <h3>Phone access</h3>
      <div className="companion-connect">
        {server?.qrSvg && (
          <div
            className="companion-qr"
            title="Scan with a phone to open the sign-in page"
            dangerouslySetInnerHTML={{ __html: server.qrSvg }}
          />
        )}
        <div className="companion-link">
          <p className="muted" style={{ marginTop: 0 }}>
            Scan the code or open this address, then enter a PIN:
          </p>
          <code>{server?.url}</code>
          <dl className="phone-pins">
            <div>
              <dt>Viewer PIN</dt>
              <dd>{server?.viewerPin}</dd>
            </div>
            <div>
              <dt>Admin PIN</dt>
              <dd>{server?.adminPin}</dd>
            </div>
          </dl>
        </div>
      </div>

      {!server?.firewallOk && (
        <div className="warning">
          ⚠ Windows Firewall could not be set up, so phones may not connect.
          Stop and start phone access, then accept the Windows prompt.
        </div>
      )}

      <label className="phone-view-row">
        Viewers see
        <select
          value={server?.viewSlot ?? 0}
          onChange={(e) => act("companion_set_view_slot", { slot: Number(e.currentTarget.value) })}
        >
          <option value={0}>The active display</option>
          {[1, 2, 3, 4, 5].map((n) => (
            <option key={n} value={n}>
              Display {n}
            </option>
          ))}
        </select>
      </label>

      <h4>Connected phones ({phones.length})</h4>
      {phones.length === 0 && <p className="muted">Nobody has signed in yet.</p>}
      {phones.map((p) => (
        <div key={p.id} className="queue-row">
          <span className="queue-main">
            {p.name}{" "}
            <span className="muted">
              {p.role} · {p.device}
              {p.online ? "" : " · away"}
            </span>
          </span>
          <button disabled={busy} onClick={() => act("companion_remove_phone", { id: p.id })}>
            Remove
          </button>
        </div>
      ))}

      <div className="phone-actions">
        {phones.some((p) => p.role === "viewer") && (
          <button disabled={busy} onClick={() => act("companion_remove_viewers")}>
            Remove all viewers
          </button>
        )}
        <button
          disabled={busy}
          title="Creates new PINs and signs every phone out"
          onClick={() => act("companion_new_pins")}
        >
          New PINs
        </button>
        <button className="danger" disabled={busy} onClick={() => act("stop_companion")}>
          Stop phone access
        </button>
      </div>
      <p className="muted">
        A removed phone can sign in again with the PIN. Use New PINs to keep it out.
      </p>
      {error && <div className="error">{error}</div>}
    </section>
  );
}
