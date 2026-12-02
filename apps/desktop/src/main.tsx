import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./styles.css";
import { App } from "./App";
import { tauriBridge } from "./core/tauri";
import type { CoreBridge } from "./core/types";

async function bridge(): Promise<CoreBridge> {
  if (import.meta.env.DEV && location.hash === "#demo") return (await import("./demo")).demoBridge();
  return tauriBridge();
}

void bridge().then((b) =>
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <App bridge={b} />
    </StrictMode>,
  ),
);
