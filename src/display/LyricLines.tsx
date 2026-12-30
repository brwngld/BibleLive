import { displayApi, type SlotView } from "./api";

/** How much of a verse a display shows at a time. Kept for every song after. */
export default function LyricLines({
  view,
  run,
}: {
  view: SlotView;
  run: (fn: () => Promise<unknown>) => Promise<void>;
}) {
  return (
    <select
      aria-label="Lines at a time"
      value={view.lyricLines}
      onChange={(e) => {
        const lines = Number(e.currentTarget.value);
        run(() => displayApi.setLyricLines(view.slot, lines));
      }}
    >
      <option value={0}>Whole verse at a time</option>
      <option value={4}>4 lines at a time</option>
      <option value={2}>2 lines at a time</option>
    </select>
  );
}
