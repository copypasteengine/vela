/// <reference types="vite/client" />
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import "./styles/tokens.css";
import "./styles/base.css";
import "./styles/components.css";
import "./styles/page-shared.css";
import "./styles/overview.css";
import "./styles/nodes.css";
import "./styles/rules.css";
import "./styles/connections.css";
import "./styles/subscriptions.css";
import "./styles/settings.css";

async function bootstrap() {
  if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
    const { installDevPreviewBridge } = await import("./devPreviewBridge");
    installDevPreviewBridge();
  }
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}

void bootstrap();
