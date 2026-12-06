/** The words of a refusal from the core, without the status code in front: "CAPABILITY_UNAVAILABLE: the
 *  model was not found" becomes "the model was not found". Anything that is not a string is unknown. */
export function reasonOf(e: unknown, fallback = "The core refused that."): string {
  const s = typeof e === "string" ? e : e instanceof Error ? e.message : "";
  const m = /^[A-Z][A-Z_]+(?:: (.+))?$/s.exec(s.trim());
  const text = (m ? (m[1] ?? "") : s).trim();
  return text ? text.charAt(0).toUpperCase() + text.slice(1) : fallback;
}
