import { useCallback, useEffect, useState } from "react";
import DeleteButton from "../DeleteButton";
import { serviceApi, type SessionItemRow, type SessionMeta } from "./api";

const when = (iso: string) => iso.replace("T", " ").replace("Z", "");

/** What was shown in the current service, and the records of past ones. */
export default function ServiceLog({
  session,
  version,
  onError,
}: {
  session: SessionMeta | null;
  /** Changes whenever a display does, so the running log stays current. */
  version: number;
  onError: (e: unknown) => void;
}) {
  const [history, setHistory] = useState<SessionMeta[]>([]);
  const [past, setPast] = useState<SessionMeta | null>(null);
  const [items, setItems] = useState<SessionItemRow[]>([]);
  const shown = past ?? session;
  const shownId = shown?.id;

  const refreshHistory = useCallback(
    () => serviceApi.list().then(setHistory).catch(onError),
    [onError],
  );
  useEffect(() => {
    refreshHistory();
  }, [refreshHistory, session]);

  useEffect(() => {
    if (!shownId) {
      setItems([]);
      return;
    }
    let current = true;
    serviceApi.items(shownId).then((r) => current && setItems(r)).catch(onError);
    return () => {
      current = false;
    };
  }, [shownId, version, onError]);

  const others = history.filter((h) => h.id !== session?.id);

  return (
    <div className="service-log">
      <div className="side-head">
        <h2>{past ? past.name : session ? "This service" : "Service log"}</h2>
        {past && <button onClick={() => setPast(null)}>Back</button>}
      </div>
      {items.length === 0 ? (
        <p className="hint">
          {shown ? "Nothing has been shown yet." : "Start a service to record what is shown."}
        </p>
      ) : (
        <ol className="log-list">
          {items.map((it, i) => (
            <li key={i}>
              <span className="hint">
                {when(it.at).slice(11, 16)} on {it.slot}
              </span>
              <span>
                {it.label || it.title}
                {it.label && it.label !== it.title && <span className="hint"> {it.title}</span>}
              </span>
            </li>
          ))}
        </ol>
      )}

      {!past && others.length > 0 && (
        <>
          <h2>Past services</h2>
          <ul className="past-list">
            {others.map((h) => (
              <li key={h.id}>
                <button className="link" onClick={() => setPast(h)}>
                  {h.name}
                  <span className="hint">{when(h.startedAt).slice(0, 16)}</span>
                </button>
                <DeleteButton
                  onDelete={() => serviceApi.remove(h.id).then(refreshHistory).catch(onError)}
                />
              </li>
            ))}
          </ul>
        </>
      )}
    </div>
  );
}
