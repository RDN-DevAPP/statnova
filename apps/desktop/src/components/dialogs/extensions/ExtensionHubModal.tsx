import React, { useEffect, useState } from "react";
import { Download, Play, Power, Puzzle, Trash2, Upload, X } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { CustomDialogSpec } from "../../../types/ipc";

export const ExtensionHubModal: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "extensions_hub");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const openDialog = useAppStore((s) => s.openDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [dialogs, setDialogs] = useState<CustomDialogSpec[]>([]);
  const [runningDialog, setRunningDialog] = useState<CustomDialogSpec | null>(null);
  const [formVals, setFormVals] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const refresh = async () => {
    try {
      const list = await tauriApi.listCustomDialogs();
      setDialogs(list);
    } catch (err) {
      setError(extractErrorMessage(err));
    }
  };

  useEffect(() => {
    if (open) {
      setError(null);
      setRunningDialog(null);
      void refresh();
    }
  }, [open]);

  if (!open) return null;

  const handleImport = async () => {
    const picked = await tauriApi.pickOpenDataFile([
      { name: "StatNova Custom Dialog", extensions: ["json"] },
    ]);
    if (!picked) return;
    try {
      const list = await tauriApi.importCustomDialogFile(picked);
      setDialogs(list);
      pushToast("Ekstensi .sncd.json berhasil diimpor", "info");
    } catch (err) {
      setError(extractErrorMessage(err));
    }
  };

  const handleExport = async (d: CustomDialogSpec) => {
    const dest = await tauriApi.pickSaveDataFile(`${d.id}.sncd.json`, [
      { name: "StatNova Custom Dialog", extensions: ["json"] },
    ]);
    if (!dest) return;
    try {
      await tauriApi.exportCustomDialogFile(d.id, dest);
      pushToast(`Diekspor ke ${dest}`, "info");
    } catch (err) {
      setError(extractErrorMessage(err));
    }
  };

  const handleRun = async () => {
    if (!runningDialog) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runCustomDialog(runningDialog.id, formVals);
      pushToast(`Dialog '${runningDialog.title}' selesai dijalankan`, "info");
      setRunningDialog(null);
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
      <div className="flex w-full max-w-4xl max-h-[88vh] flex-col rounded border border-slate-300 dark:border-slate-700 bg-white dark:bg-slate-900 text-slate-900 dark:text-slate-100 shadow-2xl overflow-hidden text-xs">
        <div className="flex items-center justify-between border-b border-slate-200 dark:border-slate-700 px-4 py-2.5 bg-slate-100 dark:bg-slate-800">
          <div className="flex items-center gap-2 font-semibold text-sm">
            <Puzzle className="h-4 w-4 text-[#0F766E]" />
            <span>Offline Extension Hub</span>
          </div>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => void handleImport()}
              className="flex items-center gap-1 rounded border border-slate-300 dark:border-slate-600 px-2 py-1 hover:bg-slate-200 dark:hover:bg-slate-700"
            >
              <Upload className="h-3.5 w-3.5" />
              <span>Import .sncd.json</span>
            </button>
            <button
              type="button"
              onClick={() => openDialog("extensions_dialog_builder")}
              className="rounded bg-[#0F4C81] px-2.5 py-1 text-white hover:bg-[#0D3D68]"
            >
              New Custom Dialog
            </button>
            <button type="button" onClick={closeDialog} className="p-1 rounded hover:bg-slate-200 dark:hover:bg-slate-700">
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        <div className="p-4 overflow-y-auto flex-1 space-y-3">
          {error && <div className="rounded border border-red-300 bg-red-50 p-2 text-red-800 dark:border-red-800 dark:bg-red-950/70 dark:text-red-200">{error}</div>}

          {runningDialog ? (
            <div className="space-y-3 rounded border border-blue-300 dark:border-blue-800 p-3 bg-blue-50/40 dark:bg-blue-950/30">
              <div className="flex items-center justify-between">
                <span className="font-semibold text-sm">Run: {runningDialog.title}</span>
                <button
                  type="button"
                  onClick={() => setRunningDialog(null)}
                  className="text-slate-600 dark:text-slate-300 hover:underline"
                >
                  Back to Hub
                </button>
              </div>
              {runningDialog.controls.map((c) => (
                <label key={c.key} className="flex flex-col gap-1">
                  <span className="font-medium">{c.label}:</span>
                  {c.kind === "var_single" ? (
                    <select
                      value={formVals[c.key] ?? ""}
                      onChange={(e) => setFormVals((p) => ({ ...p, [c.key]: e.target.value }))}
                      className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
                    >
                      <option value="">-- Select Variable --</option>
                      {variables.map((v) => (
                        <option key={v.name} value={v.name}>
                          {v.name}
                        </option>
                      ))}
                    </select>
                  ) : c.kind === "checkbox" ? (
                    <input
                      type="checkbox"
                      checked={formVals[c.key] === "true"}
                      onChange={(e) =>
                        setFormVals((p) => ({ ...p, [c.key]: e.target.checked ? "true" : "false" }))
                      }
                    />
                  ) : (
                    <input
                      type={c.kind === "numeric" ? "number" : "text"}
                      value={formVals[c.key] ?? ""}
                      onChange={(e) => setFormVals((p) => ({ ...p, [c.key]: e.target.value }))}
                      placeholder={
                        c.kind === "var_multi"
                          ? `Space-separated vars (${variables.slice(0, 3).map((v) => v.name).join(" ")})`
                          : c.default_value ?? ""
                      }
                      className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
                    />
                  )}
                </label>
              ))}
              <div className="flex justify-end gap-2">
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleRun()}
                  className="rounded bg-[#0F766E] px-4 py-1 text-white font-medium hover:bg-[#0B5E57] disabled:opacity-50"
                >
                  {busy ? "Running..." : "Execute"}
                </button>
              </div>
            </div>
          ) : dialogs.length === 0 ? (
            <div className="rounded border border-dashed border-slate-300 dark:border-slate-700 p-8 text-center text-slate-600 dark:text-slate-300">
              Belum ada ekstensi atau Custom Dialog terpasang. Klik &ldquo;New Custom Dialog&rdquo; atau impor file
              <code> .sncd.json</code> secara offline.
            </div>
          ) : (
            <div className="space-y-2">
              {dialogs.map((d) => (
                <div
                  key={d.id}
                  className="flex items-center justify-between rounded border border-slate-200 dark:border-slate-700 p-3 bg-slate-50/60 dark:bg-slate-800/40"
                >
                  <div>
                    <div className="flex items-center gap-2 font-semibold">
                      <span>{d.title}</span>
                      <span className="rounded bg-slate-200 dark:bg-slate-700 px-1.5 py-0.5 text-xs font-mono uppercase">
                        {d.execution_mode}
                      </span>
                      {!d.enabled && (
                        <span className="rounded bg-amber-100 text-amber-900 dark:bg-amber-900/50 dark:text-amber-200 px-1.5 py-0.5 text-xs">
                          Disabled
                        </span>
                      )}
                    </div>
                    <div className="text-[12.5px] text-slate-600 dark:text-slate-300 mt-0.5">{d.description}</div>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <button
                      type="button"
                      disabled={!d.enabled}
                      onClick={() => {
                        setFormVals({});
                        setRunningDialog(d);
                      }}
                      className="flex items-center gap-1 rounded bg-[#0F766E] px-2.5 py-1 text-white hover:bg-[#0B5E57] disabled:opacity-40"
                    >
                      <Play className="h-3 w-3" />
                      <span>Run</span>
                    </button>
                    <button
                      type="button"
                      onClick={() => void handleExport(d)}
                      title="Export .sncd.json"
                      className="rounded border p-1.5 hover:bg-slate-200 dark:hover:bg-slate-700"
                    >
                      <Download className="h-3.5 w-3.5" />
                    </button>
                    <button
                      type="button"
                      onClick={() =>
                        void tauriApi.toggleCustomDialog(d.id, !d.enabled).then(setDialogs)
                      }
                      title={d.enabled ? "Disable" : "Enable"}
                      className="rounded border p-1.5 hover:bg-slate-200 dark:hover:bg-slate-700"
                    >
                      <Power className="h-3.5 w-3.5" />
                    </button>
                    <button
                      type="button"
                      onClick={() => void tauriApi.deleteCustomDialog(d.id).then(setDialogs)}
                      title="Remove"
                      className="rounded border p-1.5 text-red-600 dark:text-red-400 hover:bg-red-50 dark:hover:bg-red-950"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
