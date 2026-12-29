import React, { useEffect } from "react";
import ReactDOM from "react-dom/client";
import "./index.css";
import { useAppStore } from "./store/useAppStore";
import { DataEditorWindow } from "./windows/DataEditorWindow";
import { OutputViewerWindow } from "./windows/OutputViewerWindow";
import { SyntaxEditorWindow } from "./windows/SyntaxEditorWindow";

function resolveWindowRoute(): "data" | "output" | "syntax" {
  const params = new URLSearchParams(window.location.search);
  const w = params.get("window");
  if (w === "output") return "output";
  if (w === "syntax") return "syntax";
  return "data";
}

const AppRoot: React.FC = () => {
  const initialize = useAppStore((s) => s.initialize);
  const route = resolveWindowRoute();

  useEffect(() => {
    let cleanup: (() => void) | undefined;
    void initialize().then((fn) => {
      cleanup = fn;
    });
    return () => {
      cleanup?.();
    };
  }, [initialize]);

  if (route === "output") return <OutputViewerWindow />;
  if (route === "syntax") return <SyntaxEditorWindow />;
  return <DataEditorWindow />;
};

const rootEl = document.getElementById("root");
if (rootEl) {
  ReactDOM.createRoot(rootEl).render(
    <React.StrictMode>
      <AppRoot />
    </React.StrictMode>,
  );
}
