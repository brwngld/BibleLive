import Icon from "./Icon";

/** The line under a page's header when something went wrong. */
export default function PageError({ error, onDismiss }: { error: string | null; onDismiss: () => void }) {
  if (!error) return null;
  return (
    <div className="page-error" role="alert">
      <span>{error}</span>
      <button aria-label="Dismiss" onClick={onDismiss}>
        <Icon name="close" />
      </button>
    </div>
  );
}
