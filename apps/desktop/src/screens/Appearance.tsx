import { MAX_SCALE, MIN_SCALE, THEME_LABELS, THEMES, type Prefs, type ThemeName } from "../theme";
import { Button } from "../ui/Button";

const STEPS = [0.9, 1, 1.15, 1.3, 1.5];
const names = Object.keys(THEMES) as ThemeName[];

/** How JARVIS looks: theme, text size and motion. Every change applies at once and is remembered. */
export function Appearance(props: { prefs: Prefs; onChange: (p: Prefs) => void }) {
  const { prefs: p, onChange } = props;
  const set = (change: Partial<Prefs>) => onChange({ ...p, ...change });
  const pct = Math.round(p.textScale * 100);
  return (
    <section id="sec-appearance" className="panel" aria-label="Appearance">
      <h2>Theme</h2>
      <fieldset className="choices" disabled={p.followSystem}>
        <legend>Colours</legend>
        {names.map((n) => (
          <label key={n} className="choice">
            <input type="radio" name="theme" checked={p.theme === n} onChange={() => set({ theme: n })} />
            <span className="swatch" aria-hidden="true" style={{ background: THEMES[n].bg, borderColor: THEMES[n].accent, color: THEMES[n].text }}>Aa</span>
            {THEME_LABELS[n]}
          </label>
        ))}
      </fieldset>
      <label className="check"><input type="checkbox" checked={p.followSystem} onChange={(e) => set({ followSystem: e.target.checked })} /> Follow the system (light by day, dark by night)</label>

      <h2>Text size</h2>
      <div className="row" role="group" aria-label="Text size">
        <Button onClick={() => set({ textScale: Math.max(MIN_SCALE, Math.round((p.textScale - 0.1) * 100) / 100) })} disabled={p.textScale <= MIN_SCALE} aria-label="Smaller text">A−</Button>
        <span role="status" aria-label="Text size now">{pct} %</span>
        <Button onClick={() => set({ textScale: Math.min(MAX_SCALE, Math.round((p.textScale + 0.1) * 100) / 100) })} disabled={p.textScale >= MAX_SCALE} aria-label="Larger text">A+</Button>
        {STEPS.map((s) => <Button key={s} onClick={() => set({ textScale: s })} aria-pressed={p.textScale === s}>{Math.round(s * 100)} %</Button>)}
      </div>

      <h2>Motion</h2>
      <label className="check"><input type="checkbox" checked={p.reducedMotion} onChange={(e) => set({ reducedMotion: e.target.checked })} /> Reduce motion (no animation on the avatar or the chat)</label>
      <p className="note">Your choices stay on this computer.</p>
    </section>
  );
}
