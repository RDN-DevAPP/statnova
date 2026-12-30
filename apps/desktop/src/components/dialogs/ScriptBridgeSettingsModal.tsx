import React, { useEffect, useState } from "react";
import { CheckCircle2, Loader2, RefreshCw, Terminal, X, XCircle } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../lib/tauriApi";
import { useAppStore } from "../../store/useAppStore";
import type { RuntimeStatusReport, ScriptBridgeConfig } from "../../types/ipc";

export const ScriptBridgeSettingsModal: React.FC = () => {
  const open = useAppStore((s) => s.scriptBridgeModalOpen);
  const setOpen = useAppStore((s) => s.setScriptBridgeModalOpen);
  const pushToast = useAppStore((s) => s.pushToast);

  const [enabled, setEnabled] = useState(true);
  const [pythonPath, setPythonPath] = useState("");
  const [rscriptPath, setRscriptPath] = useState("");
  const [timeoutSecs, setTimeoutSecs] = useState(60);
  const [status, setStatus] = useState<RuntimeStatusReport | null>(null);
  const [probing, setProbing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const buildConfig = (): ScriptBridgeConfig => ({
    enabled,
    python_path: pythonPath.trim() || null,
    rscript_path: rscriptPath.trim() || null,
    timeout_secs: Math.max(1, Number(timeoutSecs) || 60),
  });

  useEffect(() => {
    if (!open) return;
    setError(null);
    void (async () => {
      try {
        const cfg = await tauriApi.getScriptBridgeConfig();
        setEnabled(cfg.enabled);
        setPythonPath(cfg.python_path ?? "");
        setRscriptPath(cfg.rscript_path ?? "");
        setTimeoutSecs(cfg.timeout_secs);
        setProbing(true);
        const rep = await tauriApi.detectScriptRuntimes(cfg);
        setStatus(rep);
      } catch (err) {
        setError(extractErrorMessage(err));
      } finally {
        setProbing(false);
      }
    })();
  }, [open]);

  if (!open) return null;

  const handleProbe = async () => {
    setError(null);
    setProbing(true);
    try {
      const rep = await tauriApi.detectScriptRuntimes(buildConfig());
      setStatus(rep);
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setProbing(false);
    }
  };

  const handleSave = async () => {
    setError(null);
    setSaving(true);
    try {
      await tauriApi.updateScriptBridgeConfig(buildConfig());
      pushToast("Pengaturan Python / R Bridge berhasil disimpan.", "info");
      setOpen(false);
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-3">
      <div
        className="flex w-full max-w-[560px] flex-col rounded-sm border shadow-xl"
        style={{
          backgroundColor: "var(--snv-surface)",
          borderColor: "var(--snv-border)",
          color: "var(--snv-text)",
        }}
      >
        <div
          className="flex items-center justify-between border-b px-3 py-2"
          style={{ backgroundColor: "var(--snv-chrome-bg)", borderColor: "var(--snv-border)" }}
        >
          <div className="flex items-center gap-1.5 text-[12.5px] font-semibold">
            <Terminal className="h-4 w-4 text-[var(--snv-accent)]" />
            <span>Python 3 & R Integration Settings (Subprocess Bridge)</span>
          </div>
          <button
            type="button"
            onClick={() => setOpen(false)}
            className="rounded-sm p-0.5 hover:bg-[var(--snv-chrome-hover)]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="space-y-3 p-3.5 text-[12px]">
          <p className="text-[13px]" style={{ color: "var(--snv-text-muted)" }}>
            Mengaktifkan blok <code>BEGIN PROGRAM PYTHON3.</code> dan{" "}
            <code>BEGIN PROGRAM R.</code> di Syntax Editor menggunakan proses terisolasi dengan
            pertukaran dataset otomatis (<code>statnova.get_active_data()</code> /{" "}
            <code>statnova_get_data()</code>).
          </p>

          <label className="flex items-center gap-2 font-medium">
            <input
              type="checkbox"
              checked={enabled}
              onChange={(e) => setEnabled(e.target.checked)}
            />
            <span>Aktifkan eksekusi blok BEGIN PROGRAM (Python 3 / R)</span>
          </label>

          <div className="space-y-2">
            <label className="block">
              <span className="mb-0.5 block text-[12.5px] font-medium">
                Python 3 Executable Path (kosongkan untuk auto-detect PATH)
              </span>
              <input
                type="text"
                value={pythonPath}
                onChange={(e) => setPythonPath(e.target.value)}
                placeholder="Auto-detect: python3 / python"
                className="w-full rounded-sm border px-2 py-1 font-mono text-[13px]"
                style={{ borderColor: "var(--snv-border)", backgroundColor: "var(--snv-surface)" }}
              />
            </label>

            <label className="block">
              <span className="mb-0.5 block text-[12.5px] font-medium">
                Rscript Executable Path (kosongkan untuk auto-detect PATH)
              </span>
              <input
                type="text"
                value={rscriptPath}
                onChange={(e) => setRscriptPath(e.target.value)}
                placeholder="Auto-detect: Rscript"
                className="w-full rounded-sm border px-2 py-1 font-mono text-[13px]"
                style={{ borderColor: "var(--snv-border)", backgroundColor: "var(--snv-surface)" }}
              />
            </label>

            <label className="block">
              <span className="mb-0.5 block text-[12.5px] font-medium">
                Execution Timeout (detik)
              </span>
              <input
                type="number"
                min={1}
                max={3600}
                value={timeoutSecs}
                onChange={(e) => setTimeoutSecs(Number(e.target.value))}
                className="w-32 rounded-sm border px-2 py-1 text-[12px]"
                style={{ borderColor: "var(--snv-border)", backgroundColor: "var(--snv-surface)" }}
              />
            </label>
          </div>

          {/* Runtime Probe Card */}
          <div
            className="rounded-sm border p-2.5"
            style={{
              borderColor: "var(--snv-border)",
              backgroundColor: "var(--snv-surface-muted)",
            }}
          >
            <div className="mb-2 flex items-center justify-between">
              <span className="text-[12.5px] font-semibold uppercase tracking-wider text-[var(--snv-text-subtle)]">
                Host Runtime Detection
              </span>
              <button
                type="button"
                disabled={probing}
                onClick={() => void handleProbe()}
                className="flex items-center gap-1 rounded-sm border px-2 py-0.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
                style={{ borderColor: "var(--snv-border)" }}
              >
                {probing ? (
                  <Loader2 className="h-3 w-3 animate-spin" />
                ) : (
                  <RefreshCw className="h-3 w-3" />
                )}
                <span>Test Runtimes</span>
              </button>
            </div>

            {status && (
              <div className="space-y-1.5 text-[13px]">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-1.5">
                    {status.python3.available ? (
                      <CheckCircle2 className="h-4 w-4 text-emerald-600" />
                    ) : (
                      <XCircle className="h-4 w-4 text-amber-600" />
                    )}
                    <span className="font-semibold">Python 3:</span>
                  </div>
                  <span className="truncate font-mono text-[12.5px] text-[var(--snv-text-muted)]">
                    {status.python3.available
                      ? `${status.python3.version} (${status.python3.resolved_path})`
                      : status.python3.detail ?? "Tidak ditemukan"}
                  </span>
                </div>

                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-1.5">
                    {status.r.available ? (
                      <CheckCircle2 className="h-4 w-4 text-emerald-600" />
                    ) : (
                      <XCircle className="h-4 w-4 text-amber-600" />
                    )}
                    <span className="font-semibold">R (Rscript):</span>
                  </div>
                  <span className="truncate font-mono text-[12.5px] text-[var(--snv-text-muted)]">
                    {status.r.available
                      ? `${status.r.version} (${status.r.resolved_path})`
                      : status.r.detail ?? "Tidak ditemukan"}
                  </span>
                </div>
              </div>
            )}
          </div>

          {error && (
            <div className="rounded-sm border border-red-400 bg-red-50 px-2.5 py-1.5 text-[13px] text-red-800 dark:border-red-800 dark:bg-red-950/70 dark:text-red-200">
              {error}
            </div>
          )}
        </div>

        <div
          className="flex items-center justify-end gap-2 border-t px-3.5 py-2.5"
          style={{ backgroundColor: "var(--snv-chrome-bg)", borderColor: "var(--snv-border)" }}
        >
          <button
            type="button"
            disabled={saving}
            onClick={() => void handleSave()}
            className="rounded-sm px-4 py-1 text-[12px] font-medium text-white disabled:opacity-50"
            style={{ backgroundColor: "var(--snv-accent)" }}
          >
            {saving ? "Saving..." : "Save Settings"}
          </button>
          <button
            type="button"
            onClick={() => setOpen(false)}
            className="rounded-sm border px-3 py-1 text-[12px] hover:bg-[var(--snv-chrome-hover)]"
            style={{ borderColor: "var(--snv-border)" }}
          >
            Cancel
          </button>
        </div>
      </div>
    </div>
  );
};
