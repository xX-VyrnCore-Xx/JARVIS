/** Announces a change to screen readers without moving focus. */
export function Live({ text }: { text: string }) {
  return <div role="status" aria-live="polite" className="sr-only">{text}</div>;
}
