/** What to do about a provider problem, in words, from the reason text the core gave. The reason itself is
 *  shown as well; this only adds the next step. Unknown reasons get no hint rather than a guess. */
export function hintFor(reason: string): string | null {
  const r = reason.toLowerCase();
  if (/\b402\b|payment|credit|quota/.test(r)) return "Add credit with the provider, or choose a free model in the providers file.";
  if (/\b410\b|no longer offered|not found|\b404\b/.test(r)) return "Choose another model in the providers file.";
  if (/rejected the key|\b401\b|\b403\b|unauthor|forbidden|invalid key/.test(r)) return "Check the API key under API keys, then test the connection.";
  if (/\b429\b|rate limit|too many/.test(r)) return "Wait a minute and try again, or lower the request rate.";
  if (/timed out|timeout|unreachable|network|connect/.test(r)) return "Check the internet connection, then test the connection.";
  return null;
}
