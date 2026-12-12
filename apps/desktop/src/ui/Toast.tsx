import { useEffect } from "react";

/** One confirmation pop-up for the whole app: it says what was just done, stays a few seconds, and goes away
 *  by itself or with its button. It is also the screen-reader announcement, so no page repeats the text. */
export function Toast({ text, stamp, onClose, ms = 4500 }: { text: string; stamp: number; onClose: () => void; ms?: number }) {
  useEffect(() => {
    if (!text) return;
    const t = setTimeout(onClose, ms);
    return () => clearTimeout(t);
  }, [text, stamp, ms, onClose]);
  return (
    <div className="toast-zone" role="status" aria-live="polite">
      {text && (
        <div className="toast" key={stamp}>
          <span className="toast-mark" aria-hidden="true">✓</span>
          <span className="toast-text">{text}</span>
          <button type="button" className="toast-close" aria-label="Dismiss" onClick={onClose}>×</button>
        </div>
      )}
    </div>
  );
}
