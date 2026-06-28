import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./styles.css";
import "@fontsource-variable/hanken-grotesk";
import "@fontsource/ibm-plex-mono";
import "@fontsource/fraunces/900.css";
import { App } from "./App";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
