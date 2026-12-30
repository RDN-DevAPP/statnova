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

interface BoundaryState {
  error: Error | null;
}

class WindowErrorBoundary extends React.Component<
  { children: React.ReactNode },
  BoundaryState
> {
  state: BoundaryState = { error: null };

  static getDerivedStateFromError(error: Error): BoundaryState {
    return { error };
  }

  render() {
    if (this.state.error) {
      return (
        <div
          className="flex h-screen w-screen flex-col items-center justify-center gap-3 p-6 text-center text-xs"
          style={{ backgroundColor: "var(--snv-surface)", color: "var(--snv-text)" }}
        >
          <div className="font-semibold text-sm text-red-600 dark:text-red-400">
            StatNova mengalami kesalahan tampilan
          </div>
          <pre
            className="max-w-lg overflow-auto rounded-sm border p-3 text-left font-mono text-[12.5px]"
            style={{
              backgroundColor: "var(--snv-surface-muted)",
              borderColor: "var(--snv-border)",
            }}
          >
            {this.state.error.message}
          </pre>
          <button
            type="button"
            onClick={() => window.location.reload()}
            className="rounded-sm px-4 py-1.5 font-medium text-white"
            style={{ backgroundColor: "var(--snv-accent)" }}
          >
            Muat Ulang Jendela
          </button>
        </div>
      );
    }
    return this.props.children;
  }
}

const rootEl = document.getElementById("root");
if (rootEl) {
  ReactDOM.createRoot(rootEl).render(
    <React.StrictMode>
      <WindowErrorBoundary>
        <AppRoot />
      </WindowErrorBoundary>
    </React.StrictMode>,
  );
}
