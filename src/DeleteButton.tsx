import { useState } from "react";

/** Asks once more in place before deleting. */
export default function DeleteButton({ onDelete, disabled }: { onDelete: () => void; disabled?: boolean }) {
  const [asking, setAsking] = useState(false);
  if (!asking || disabled)
    return (
      <button type="button" disabled={disabled} onClick={() => setAsking(true)}>
        Delete…
      </button>
    );
  return (
    <>
      <button
        type="button"
        className="danger"
        onClick={() => {
          setAsking(false);
          onDelete();
        }}
      >
        Delete
      </button>
      <button type="button" onClick={() => setAsking(false)}>
        Keep
      </button>
    </>
  );
}
