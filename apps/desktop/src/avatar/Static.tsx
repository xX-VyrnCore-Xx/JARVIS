import type { AvatarState } from "./machine";

const WORDS: Record<AvatarState, string> = {
  idle: "Ready", listening: "Listening", thinking: "Thinking", speaking: "Speaking", working: "Working", error: "Needs attention",
};
export const stateWords = (s: AvatarState): string => WORDS[s];

/** The picture that needs no GPU: a ring whose style says the state. Always available as the fallback. */
export function StaticAvatar({ state }: { state: AvatarState }) {
  return <div className={`ring ring-${state}`} data-avatar="static" aria-hidden="true" />;
}
