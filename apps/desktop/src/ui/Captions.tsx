import { Live } from "./Live";

/** The words of what the assistant is saying, shown under the avatar and announced once by the screen
 *  reader. Plain text only: the words of an answer are never treated as markup. */
export function Captions({ lines }: { lines: string[] }) {
  if (lines.length === 0) return null;
  return (
    <section className="captions" aria-label="Captions">
      <Live text={lines[lines.length - 1]} />
      {lines.map((l, i) => <p key={`${i}-${l.slice(0, 12)}`} aria-hidden="true" className={i === lines.length - 1 ? "caption latest" : "caption"}>{l}</p>)}
    </section>
  );
}
