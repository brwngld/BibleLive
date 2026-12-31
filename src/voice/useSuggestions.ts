import { useCallback, useEffect, useState } from "react";
import { displayApi } from "../display/api";
import { onAutoShown, onSuggestion, voiceApi, type Suggestion } from "./api";

type Run = (fn: () => Promise<unknown>) => Promise<void>;

/** Scripture and songs the app has heard, for the pages that offer to show it. */
export function useSuggestions(run: Run) {
  const [all, setAll] = useState<Suggestion[]>([]);
  /** Display each match went to by itself, while Undo is still offered. */
  const [autoShown, setAutoShown] = useState<Record<string, number>>({});

  useEffect(() => {
    run(async () => setAll(await voiceApi.suggestions()));
    const subscriptions = [
      onSuggestion(({ suggestion: s }) =>
        // The same verse is often heard twice, first live and then confirmed:
        // the newer one takes the place of the one still waiting.
        setAll((prev) =>
          [
            s,
            ...prev.filter(
              (p) =>
                p.id !== s.id &&
                !(p.status === "pending" && p.itemId === s.itemId && p.sectionKey === s.sectionKey),
            ),
          ].slice(0, 40),
        ),
      ),
      onAutoShown((e) => {
        setAutoShown((prev) => ({ ...prev, [e.id]: e.slot }));
        window.setTimeout(() => setAutoShown(({ [e.id]: _, ...rest }) => rest), e.undoMs);
      }),
    ];
    return () => subscriptions.forEach((s) => s.then((off) => off()));
  }, [run]);

  /** Shows a suggestion on a display, or ignores it when slot is null. */
  const respond = useCallback(
    (s: Suggestion, slot: number | null) =>
      run(async () => {
        if (slot !== null) {
          await (s.itemId.startsWith("bible-")
            ? displayApi.setScripture(slot, s.itemId, [s.showKey])
            : displayApi.setSection(slot, s.itemId, s.sectionKey));
        }
        await voiceApi.respond(s.id, slot !== null);
        const status = slot !== null ? "shown" : "ignored";
        setAll((prev) => prev.map((x) => (x.id === s.id ? { ...x, status } : x)));
      }),
    [run],
  );

  return {
    pending: all.filter((s) => s.status === "pending"),
    earlier: all.filter((s) => s.status !== "pending"),
    undoable: all.filter((s) => s.id in autoShown),
    autoShown,
    respond,
  };
}
