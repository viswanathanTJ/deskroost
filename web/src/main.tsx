import "@xterm/xterm/css/xterm.css";
import "./app.css";
import "./web.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { prepareInstall } from "./Install";
import "./around";
import "./tmux-order";
import { begin } from "./state";

prepareInstall();
const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
begin();
