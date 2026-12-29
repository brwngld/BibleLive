import { useEffect, useState } from "react";
import "./page.css"; // before the pages, which refine it
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import LibraryPage from "./library/LibraryPage";
import VoicePage from "./voice/VoicePage";
import DisplaysPage from "./display/DisplaysPage";
import LivePage from "./live/LivePage";
import Sidebar, { PAGES, type MenuAction, type Tab } from "./menu/Sidebar";
import SettingsPage, { type SettingsSection } from "./settings/SettingsPage";
import ShortcutsDialog from "./menu/ShortcutsDialog";
import { serviceApi } from "./live/api";

export default function App() {
  const [tab, setTab] = useState<Tab>("library");
  const [section, setSection] = useState<SettingsSection>("sound");
  const [dialog, setDialog] = useState<null | "shortcuts">(null);
  const [importing, setImporting] = useState(false);
  // Backup/restore: pending restore path awaits confirmation; notice is a
  // transient status message.
  const [confirmRestore, setConfirmRestore] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  // Ctrl+1..5 switches pages in the operator window only — display
  // outputs are separate windows and never see these keys.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey && !e.altKey && !e.shiftKey) {
        const n = Number(e.key);
        if (n >= 1 && n <= PAGES.length) {
          e.preventDefault();
          setImporting(false);
          setTab(PAGES[n - 1].tab);
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  function onMenuAction(a: MenuAction) {
    switch (a.kind) {
      case "go":
        setImporting(false);
        setTab(a.tab);
        if (a.section) setSection(a.section);
        break;
      case "import":
        setTab("library");
        setImporting(true);
        break;
      case "applyProfile":
        invoke("apply_display_profile", { name: a.name }).catch((e) => setNotice(String(e)));
        break;
      case "blankAll":
        serviceApi.blankAll(a.blank).catch((e) => setNotice(String(e)));
        break;
      case "openDataFolder":
        invoke("open_data_folder").catch(console.error);
        break;
      case "backup":
        setBusy(true);
        saveDialog({
          defaultPath: `biblelive-backup-${new Date().toISOString().slice(0, 10)}.json`,
          filters: [{ name: "BibleLive backup", extensions: ["json"] }],
        })
          .then((path) => {
            if (typeof path === "string") {
              return invoke<number>("backup_data", { path }).then((bytes) =>
                setNotice(
                  `Backup saved — ${(bytes / 1048576).toFixed(1)} MB. Keep the file somewhere safe.`,
                ),
              );
            }
          })
          .catch((e) => setNotice(`Backup failed: ${e}`))
          .finally(() => setBusy(false));
        break;
      case "restore":
        openDialog({
          multiple: false,
          filters: [{ name: "BibleLive backup", extensions: ["json"] }],
        })
          .then((path) => {
            if (typeof path === "string") setConfirmRestore(path);
          })
          .catch(console.error);
        break;
      case "shortcuts":
        setDialog("shortcuts");
        break;
      case "exit":
        // The main window's close handler (Rust) exits the whole app,
        // taking any open display outputs with it.
        getCurrentWindow().close().catch(console.error);
        break;
    }
  }

  return (
    <div className="app">
      <Sidebar tab={tab} onAction={onMenuAction} />

      <main className="app-main">
        {tab === "library" ? (
          <LibraryPage importing={importing} onImporting={setImporting} />
        ) : tab === "displays" ? (
          <DisplaysPage />
        ) : tab === "voice" ? (
          <VoicePage />
        ) : tab === "settings" ? (
          <SettingsPage section={section} onAction={onMenuAction} />
        ) : (
          <LivePage />
        )}
      </main>

      {dialog === "shortcuts" && <ShortcutsDialog onClose={() => setDialog(null)} />}

      {confirmRestore && (
        <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && setConfirmRestore(null)}>
          <div className="modal">
            <h2>Restore from backup?</h2>
            <p>
              This <b>replaces everything</b> currently in the app — library,
              slides, templates, settings and service history — with the
              contents of:
            </p>
            <p className="muted" style={{ wordBreak: "break-all" }}>{confirmRestore}</p>
            <div className="form-actions">
              <button
                className="primary"
                disabled={busy}
                onClick={() =>
                  invoke("restore_data", { path: confirmRestore })
                    .then(() => {
                      setConfirmRestore(null);
                      window.location.reload(); // reload every page's data
                    })
                    .catch((e) => {
                      setConfirmRestore(null);
                      setNotice(`Restore failed: ${e}`);
                    })
                }
              >
                {busy ? "Restoring…" : "Replace everything"}
              </button>
              <button onClick={() => setConfirmRestore(null)}>Cancel</button>
            </div>
          </div>
        </div>
      )}

      {notice && (
        <div className="notice-bar" role="status">
          <span>{notice}</span>
          <button onClick={() => setNotice(null)}>Close</button>
        </div>
      )}
    </div>
  );
}
