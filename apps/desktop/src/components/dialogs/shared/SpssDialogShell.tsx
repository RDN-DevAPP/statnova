import React, { useEffect } from "react";
import { HelpCircle, Loader2, X } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";

interface SpssDialogShellProps {
  title: string;
  open: boolean;
  onClose: () => void;
  onOk: () => void | Promise<void>;
  onReset?: () => void;
  syntaxPreview?: string;
  buildPasteRequest?: () => Record<string, unknown> | null;
  buildProcedurePaste?: () => { procedureId: string; params: ProcedureParams } | null;
  helpText?: string;
  okLabel?: string;
  okDisabled?: boolean;
  busy?: boolean;
  error?: string | null;
  maxWidthClass?: string;
  children: React.ReactNode;
}

/**
 * Standard IBM SPSS-style modal dialog chrome (`OK`, `Paste`, `Reset`, `Cancel`, `Help`)
 * with `Esc` to close, `Ctrl+Enter` to submit, inline validation error banner, and
 * clipboard syntax draft copy on `Paste`.
 */
export const SpssDialogShell: React.FC<SpssDialogShellProps> = ({
  title,
  open,
  onClose,
  onOk,
  onReset,
  syntaxPreview,
  buildPasteRequest,
  buildProcedurePaste,
  helpText,
  okLabel = "OK",
  okDisabled = false,
  busy = false,
  error = null,
  maxWidthClass = "max-w-[740px]",
  children,
}) => {
  const pushToast = useAppStore((s) => s.pushToast);
  const pasteSyntaxToEditor = useAppStore((s) => s.pasteSyntaxToEditor);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        onClose();
      } else if ((e.ctrlKey || e.metaKey) && e.key === "Enter" && !okDisabled && !busy) {
        e.preventDefault();
        void onOk();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, onClose, onOk, okDisabled, busy]);

  if (!open) return null;

  const handlePasteSyntax = async () => {
    if (buildProcedurePaste) {
      const req = buildProcedurePaste();
      if (req) {
        try {
          await tauriApi.pasteProcedureSyntax(req.procedureId, req.params);
          onClose();
          return;
        } catch (err) {
          pushToast(extractErrorMessage(err), "error");
          return;
        }
      }
    }
    if (buildPasteRequest) {
      const req = buildPasteRequest();
      if (req) {
        try {
          await tauriApi.generateAndPasteSyntax(req);
          onClose();
          return;
        } catch (err) {
          pushToast(extractErrorMessage(err), "error");
          return;
        }
      }
    }
    const draft = syntaxPreview?.trim() || `* ${title}.\nEXECUTE.`;
    const ok = await pasteSyntaxToEditor(draft);
    if (ok) {
      onClose();
    }
  };

  const handleHelp = () => {
    pushToast(
      helpText ?? `${title} — Konfigurasikan variabel lalu klik OK untuk mengeksekusi.`,
      "info",
    );
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
      <div
        className={`flex max-h-[90vh] w-full flex-col rounded-sm border shadow-xl ${maxWidthClass}`}
        style={{
          backgroundColor: "var(--snv-surface)",
          borderColor: "var(--snv-border)",
          color: "var(--snv-text)",
        }}
      >
        {/* Title bar */}
        <div
          className="flex shrink-0 items-center justify-between border-b px-4 py-2.5"
          style={{
            backgroundColor: "var(--snv-chrome-bg)",
            borderColor: "var(--snv-border)",
          }}
        >
          <span className="text-sm font-semibold">{title}</span>
          <button
            type="button"
            onClick={onClose}
            className="rounded-sm p-1 hover:bg-[var(--snv-chrome-hover)]"
            title="Close (Esc)"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Body */}
        <div className="flex-1 overflow-y-auto p-4 text-[13px]">{children}</div>

        {/* Inline Error Banner */}
        {error && (
          <div className="mx-4 mb-2 rounded-sm border border-red-400 bg-red-50 px-3 py-2 text-xs text-red-800 dark:border-red-800 dark:bg-red-950/70 dark:text-red-200">
            {error}
          </div>
        )}

        {/* Classic SPSS Bottom Button Bar */}
        <div
          className="flex shrink-0 items-center justify-between gap-2 border-t px-4 py-3"
          style={{
            backgroundColor: "var(--snv-chrome-bg)",
            borderColor: "var(--snv-border)",
          }}
        >
          <div className="flex items-center gap-2">
            <button
              type="button"
              disabled={busy}
              onClick={() => void handlePasteSyntax()}
              className="rounded-sm border px-3.5 py-1.5 text-[13px] hover:bg-[var(--snv-chrome-hover)] disabled:opacity-45"
              style={{ borderColor: "var(--snv-border)" }}
              title="Paste syntax ke Syntax Editor"
            >
              Paste
            </button>
            {onReset && (
              <button
                type="button"
                disabled={busy}
                onClick={onReset}
                className="rounded-sm border px-3.5 py-1.5 text-[13px] hover:bg-[var(--snv-chrome-hover)] disabled:opacity-45"
                style={{ borderColor: "var(--snv-border)" }}
              >
                Reset
              </button>
            )}
            <button
              type="button"
              onClick={handleHelp}
              className="flex items-center gap-1.5 rounded-sm border px-3 py-1.5 text-[13px] hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <HelpCircle className="h-4 w-4" />
              <span>Help</span>
            </button>
          </div>

          <div className="flex items-center gap-2">
            <button
              type="button"
              disabled={okDisabled || busy}
              onClick={() => void onOk()}
              className="flex min-w-[80px] items-center justify-center gap-1.5 rounded-sm px-4 py-1.5 text-[13px] font-medium disabled:opacity-45"
              style={{
                backgroundColor: "var(--snv-accent)",
                color: "var(--snv-accent-fg)",
              }}
              title="Execute (Ctrl+Enter)"
            >
              {busy && <Loader2 className="h-4 w-4 animate-spin" />}
              <span>{okLabel}</span>
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={onClose}
              className="min-w-[80px] rounded-sm border px-4 py-1.5 text-[13px] hover:bg-[var(--snv-chrome-hover)] disabled:opacity-45"
              style={{ borderColor: "var(--snv-border)" }}
            >
              Cancel
            </button>
          </div>
        </div>
      </div>
    </div>
  );
};
