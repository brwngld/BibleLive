/** A search excerpt. The backend puts [brackets] around the matched words;
 *  the text itself may be imported, so it is never treated as HTML. */
export default function Snippet({ text }: { text: string }) {
  return (
    <span className="snippet">
      {text.split(/\[([^\]]*)\]/).map((part, i) => (i % 2 ? <mark key={i}>{part}</mark> : part))}
    </span>
  );
}
