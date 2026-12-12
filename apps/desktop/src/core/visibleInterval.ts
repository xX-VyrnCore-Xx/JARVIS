/** setInterval that does nothing while the window is hidden or minimised, so polling costs no CPU, no IPC and no
 *  battery when nobody can see the result. It returns a normal interval id: clearInterval works on it. */
export function visibleInterval(fn: () => void, ms: number): ReturnType<typeof setInterval> {
  return setInterval(() => { if (typeof document === "undefined" || !document.hidden) fn(); }, ms);
}
