import { useEffect, useMemo, useRef, useState } from "react";

export interface Command { id: string; label: string; group: string; run: () => void }

/** Every word typed must appear in the label or the group, in any order, ignoring case. */
export function filterCommands(all: Command[], query: string): Command[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  return all.filter((c) => words.every((w) => `${c.group} ${c.label}`.toLowerCase().includes(w)));
}

/** Type to find a screen or a setting and press Enter. Arrow keys move, Escape closes, nothing runs
 *  until Enter or a click. The list is only things the window already offers; it asks the core nothing. */
export function Palette(props: { commands: Command[]; onClose: () => void }) {
  const [q, setQ] = useState("");
  const [at, setAt] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const list = useMemo(() => filterCommands(props.commands, q), [props.commands, q]);
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    input.current?.focus();
    return () => before?.focus?.();
  }, []);
  const pick = (c: Command | undefined) => { if (!c) return; props.onClose(); c.run(); };
  const shown = Math.min(at, Math.max(0, list.length - 1));
  return (
    <div className="scrim" onMouseDown={(e) => { if (e.target === e.currentTarget) props.onClose(); }}>
      <div role="dialog" aria-modal="true" aria-label="Command palette" className="dialog palette"
        onKeyDown={(e) => {
          if (e.key === "Escape") { e.preventDefault(); props.onClose(); }
          else if (e.key === "ArrowDown") { e.preventDefault(); setAt(Math.min(list.length - 1, shown + 1)); }
          else if (e.key === "ArrowUp") { e.preventDefault(); setAt(Math.max(0, shown - 1)); }
          else if (e.key === "Enter" && !e.nativeEvent.isComposing) { e.preventDefault(); pick(list[shown]); }
          else if (e.key === "Tab") e.preventDefault(); // focus stays on the field: the list is driven by the arrows
        }}>
        <input ref={input} type="search" role="combobox" aria-expanded="true" aria-controls="palette-list" aria-activedescendant={list[shown] ? `pal-${list[shown].id}` : undefined}
          aria-label="Type a command" placeholder="Go to a screen or change a setting…" value={q} onChange={(e) => { setQ(e.target.value); setAt(0); }} />
        <ul id="palette-list" role="listbox" aria-label="Commands">
          {list.map((c, i) => (
            <li key={c.id} id={`pal-${c.id}`} role="option" aria-selected={i === shown} onClick={() => pick(c)} className={i === shown ? "on" : undefined}>
              <span className="note">{c.group}</span> {c.label}
            </li>
          ))}
        </ul>
        {list.length === 0 && <p role="status" className="note">Nothing matches.</p>}
        <p className="note">↑ ↓ to choose, Enter to open, Esc to close.</p>
      </div>
    </div>
  );
}
