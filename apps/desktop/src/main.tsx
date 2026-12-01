import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { ping } from "./smoke";

// M0 toolchain smoke: proves React + TS + Vite build. Real UI arrives in M3.
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <p>{ping()}</p>
  </StrictMode>,
);
