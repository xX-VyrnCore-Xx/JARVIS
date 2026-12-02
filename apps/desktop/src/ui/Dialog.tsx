import { useEffect, useRef, type ReactNode } from "react";

/** Modal that asks for a decision. Focus moves in, stays in (Tab wraps), Escape means "no", and focus
 *  returns to where it was. `onDismiss` is the safe answer. */
export function DecisionDialog(props: { title: string; onDismiss: () => void; children: ReactNode; describedBy?: string }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    const box = ref.current!;
    const focusable = () => Array.from(box.querySelectorAll<HTMLElement>("button, [href], input, select, textarea, [tabindex]:not([tabindex='-1'])"))
      .filter((e) => !e.hasAttribute("disabled"));
    // Start on the safe choice when the dialog marks one, otherwise on the first control.
    (box.querySelector<HTMLElement>("[data-initial-focus]") ?? focusable()[0] ?? box).focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") { e.preventDefault(); props.onDismiss(); return; }
      if (e.key !== "Tab") return;
      const f = focusable();
      if (f.length === 0) { e.preventDefault(); return; }
      const first = f[0], last = f[f.length - 1];
      if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus(); }
      else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
    };
    box.addEventListener("keydown", onKey);
    return () => { box.removeEventListener("keydown", onKey); before?.focus?.(); };
  }, [props.onDismiss]);
  return (
    <div className="scrim">
      <div ref={ref} role="alertdialog" aria-modal="true" aria-label={props.title} aria-describedby={props.describedBy} tabIndex={-1} className="dialog">
        <h2>{props.title}</h2>
        {props.children}
      </div>
    </div>
  );
}
