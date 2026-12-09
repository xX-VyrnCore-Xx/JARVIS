import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./styles.css";
import { App } from "./App";
import { tauriBridge } from "./core/tauri";
import type { CoreBridge } from "./core/types";
import { wantsDemo } from "./core/preview";

async function bridge(): Promise<CoreBridge> {
  if (wantsDemo(import.meta.env, location.hash)) return (await import("./demo")).demoBridge();
  return tauriBridge();
}

void bridge().then((b) =>
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <App bridge={b} />
    </StrictMode>,
  ),
);
