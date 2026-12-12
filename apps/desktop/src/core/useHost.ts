import { visibleInterval } from "./visibleInterval";
import { useEffect, useState } from "react";
import type { CoreBridge, Host } from "./types";

/** The host's state as the core reports it, refreshed every few seconds. `null` until the first answer
 *  or when the core cannot be reached: consumers then assume moderate conditions, not calm ones. */
export function useHost(bridge: CoreBridge, everyMs = 3000): Host | null {
  const [host, setHost] = useState<Host | null>(null);
  useEffect(() => {
    let alive = true;
    const poll = () => bridge.host().then((h) => alive && setHost(h), () => alive && setHost(null));
    void poll();
    const id = visibleInterval(poll, everyMs);
    return () => { alive = false; clearInterval(id); };
  }, [bridge, everyMs]);
  return host;
}
