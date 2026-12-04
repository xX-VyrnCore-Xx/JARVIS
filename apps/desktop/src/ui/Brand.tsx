/** The JARVIS mark: a reactor ring with an opening at the top and a geometric J. Decorative: the
 *  words next to it carry the meaning, so it is hidden from assistive technology. */
export function Logo({ size = 32 }: { size?: number }) {
  return (
    <svg className="logo" width={size} height={size} viewBox="0 0 64 64" aria-hidden="true" focusable="false">
      <g fill="none" strokeLinecap="round" strokeWidth="3.6">
        <path d="M44.6 8.6A26 26 0 0 1 58 32" stroke="var(--c-accent)" />
        <path d="M56.8 40A26 26 0 0 1 38 57.4" stroke="var(--c-accent)" />
        <path d="M26 57.4A26 26 0 0 1 6.6 36" stroke="var(--c-accent)" />
        <path d="M6.9 27A26 26 0 0 1 20 9.2" stroke="var(--c-accent)" />
        <path d="M27 21.5h11M32.5 21.5v18.5a8 8 0 0 1-8 8" stroke="var(--c-text)" strokeWidth="5.2" />
      </g>
    </svg>
  );
}
