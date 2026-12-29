import React, { Suspense, lazy, useEffect } from "react";
import ReactDOM from "react-dom/client";
import "./index.css";
import { useAppStore } from "./store/useAppStore";

const DataEditorWindow = lazy(() =>
  import("./windows/DataEditorWindow").then((m) => ({ default: m.DataEditorWindow })),
);
const OutputViewerWindow = lazy(() =>
  import("./windows/OutputViewerWindow").then((m) => ({ default: m.OutputViewerWindow })),
);
const SyntaxEditorWindow = lazy(() =>
  import("./windows/SyntaxEditorWindow").then((m) => ({ default: m.SyntaxEditorWindow })),
);

function resolveWindowRoute(): "data" | "output" | "syntax" {
  const params = new URLSearchParams(window.location.search);
  const w = params.get("window");
  if (w === "output") return "output";
  if (w === "syntax") return "syntax";
  return "data";
}

const WindowFallback: React.FC = () => (
  <div
    className="flex h-screen w-screen items-center justify-center text-xs"
    style={{ backgroundColor: "var(--snv-surface)", color: "var(--snv-text-muted)" }}
  >
    Loading StatNova...
  </div>
);

const AppRoot: React.FC = () => {
  const initialize = useAppStore((s) => s.initialize);
  const route = resolveWindowRoute();

  useEffect(() => {
    let cleanup: (() => void) | undefined;
    void initialize(route).then((fn) => {
      cleanup = fn;
    });
    return () => {
      cleanup?.();
    };
  }, [initialize, route]);

  return (
    <Suspense fallback={<WindowFallback />}>
      {route === "output" ? (
        <OutputViewerWindow />
      ) : route === "syntax" ? (
        <SyntaxEditorWindow />
      ) : (
        <DataEditorWindow />
      )}
    </Suspense>
  );
};

const rootEl = document.getElementById("root");
if (rootEl) {
  ReactDOM.createRoot(rootEl).render(
    <React.StrictMode>
      <AppRoot />
    </React.StrictMode>,
  );
}
