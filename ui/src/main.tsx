import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "@/App";
import "@/index.css";
import { isTauri } from "@tauri-apps/api/core";

if (import.meta.env.DEV && !isTauri()) {
  const { setupBrowserPreview } = await import("@/lib/browser-preview");
  setupBrowserPreview();
}

const root = document.getElementById("root");
if (!root) throw new Error("Root element missing");
createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
