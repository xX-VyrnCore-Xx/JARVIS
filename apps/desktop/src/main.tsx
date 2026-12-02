import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./styles.css";
import { App } from "./App";
import { tauriBridge } from "./core/tauri";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App bridge={tauriBridge()} />
  </StrictMode>,
);
