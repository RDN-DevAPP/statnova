import React from "react";
import { AlertCircle, AlertTriangle, Info, X } from "lucide-react";
import { useAppStore } from "../store/useAppStore";

export const ToastHost: React.FC = () => {
  const toasts = useAppStore((s) => s.toasts);
  const dismissToast = useAppStore((s) => s.dismissToast);

  if (toasts.length === 0) return null;

  return (
    <div className="pointer-events-none fixed bottom-8 right-3 z-50 flex flex-col gap-1.5">
      {toasts.map((t) => {
        const Icon =
          t.level === "error" ? AlertCircle : t.level === "warning" ? AlertTriangle : Info;
        const accentColor =
          t.level === "error"
            ? "#DC2626"
            : t.level === "warning"
              ? "#D97706"
              : "var(--snv-accent)";
        return (
          <div
            key={t.id}
            className="pointer-events-auto flex max-w-[360px] items-start gap-2 rounded-sm border px-2.5 py-2 text-[12px] shadow-lg"
            style={{
              backgroundColor: "var(--snv-surface)",
              borderColor: "var(--snv-border)",
              borderLeftWidth: "3px",
              borderLeftColor: accentColor,
              color: "var(--snv-text)",
            }}
          >
            <Icon className="mt-0.5 h-3.5 w-3.5 shrink-0" style={{ color: accentColor }} />
            <span className="flex-1 leading-snug">{t.message}</span>
            <button
              type="button"
              onClick={() => dismissToast(t.id)}
              className="rounded-sm p-0.5 hover:bg-[var(--snv-chrome-hover)]"
            >
              <X className="h-3 w-3" />
            </button>
          </div>
        );
      })}
    </div>
  );
};
