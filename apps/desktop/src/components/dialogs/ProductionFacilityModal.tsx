import React, { useState } from "react";
import {
  CheckCircle2,
  FolderOpen,
  Loader2,
  Play,
  Plus,
  Save,
  Trash2,
  X,
} from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../lib/tauriApi";
import { useAppStore } from "../../store/useAppStore";
import type { BatchOutputFormat, ProductionJobReport, ProductionJobSpec } from "../../types/ipc";

interface ParamRow {
  key: string;
  value: string;
}

export const ProductionFacilityModal: React.FC = () => {
  const open = useAppStore((s) => s.productionModalOpen);
  const setOpen = useAppStore((s) => s.setProductionModalOpen);
  const pushToast = useAppStore((s) => s.pushToast);

  const [jobName, setJobName] = useState("StatNova Production Job");
  const [description, setDescription] = useState("");
  const [scriptPaths, setScriptPaths] = useState<string[]>([]);
  const [inlineScript, setInlineScript] = useState("");
  const [params, setParams] = useState<ParamRow[]>([{ key: "cohort", value: "2026" }]);
  const [outputPath, setOutputPath] = useState("");
  const [outputFormat, setOutputFormat] = useState<BatchOutputFormat>("html");
  const [stopOnError, setStopOnError] = useState(true);
  const [busy, setBusy] = useState(false);
  const [report, setReport] = useState<ProductionJobReport | null>(null);
  const [error, setError] = useState<string | null>(null);

  if (!open) return null;

  const buildSpec = (): ProductionJobSpec => {
    const paramMap: Record<string, string> = {};
    for (const p of params) {
      const k = p.key.trim();
      if (k) paramMap[k] = p.value;
    }
    return {
      name: jobName.trim() || "Production Job",
      description: description.trim() || null,
      script_paths: scriptPaths,
      inline_script: inlineScript.trim() || null,
      parameters: paramMap,
      output_path: outputPath.trim() || null,
      output_format: outputFormat,
      stop_on_error: stopOnError,
      working_dir: null,
    };
  };

  const handleAddScript = async () => {
    const picked = await tauriApi.pickOpenSyntaxFile();
    if (picked && !scriptPaths.includes(picked)) {
      setScriptPaths((prev) => [...prev, picked]);
    }
  };

  const handleLoadSpj = async () => {
    setError(null);
    try {
      const picked = await tauriApi.pickOpenProductionJobFile();
      if (!picked) return;
      const spec = await tauriApi.loadProductionJobFile(picked);
      setJobName(spec.name);
      setDescription(spec.description ?? "");
      setScriptPaths(spec.script_paths ?? []);
      setInlineScript(spec.inline_script ?? "");
      const entries = Object.entries(spec.parameters ?? {}).map(([key, value]) => ({
        key,
        value,
      }));
      setParams(entries.length > 0 ? entries : [{ key: "", value: "" }]);
      setOutputPath(spec.output_path ?? "");
      setOutputFormat(spec.output_format ?? "html");
      setStopOnError(spec.stop_on_error ?? true);
      pushToast(`Loaded production job '${spec.name}'`, "info");
    } catch (err) {
      setError(extractErrorMessage(err));
    }
  };

  const handleSaveSpj = async () => {
    setError(null);
    try {
      const picked = await tauriApi.pickSaveProductionJobFile(`${jobName || "job"}.spj`);
      if (!picked) return;
      await tauriApi.saveProductionJobFile(buildSpec(), picked);
      pushToast(`Saved production job to ${picked}`, "info");
    } catch (err) {
      setError(extractErrorMessage(err));
    }
  };

  const handlePickOutput = async () => {
    const ext = outputFormat === "json" ? "json" : outputFormat === "text" ? "txt" : "html";
    const picked = await tauriApi.pickSaveReportFile(`report.${ext}`);
    if (picked) setOutputPath(picked);
  };

  const handleRun = async () => {
    setError(null);
    setReport(null);
    const spec = buildSpec();
    if (spec.script_paths.length === 0 && !spec.inline_script) {
      setError("Tambahkan minimal 1 file sintaks (.sps) atau isi inline script.");
      return;
    }
    setBusy(true);
    try {
      const res = await tauriApi.runProductionJobUi(spec);
      setReport(res);
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-3">
      <div
        className="flex max-h-[90vh] w-full max-w-[740px] flex-col rounded-sm border shadow-xl"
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
          <span className="text-[12.5px] font-semibold">
            Production Facility — Batch Job Runner (.spj)
          </span>
          <button
            type="button"
            onClick={() => setOpen(false)}
            className="rounded-sm p-0.5 hover:bg-[var(--snv-chrome-hover)]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="flex-1 space-y-3 overflow-y-auto p-3.5 text-[12px]">
          <div className="flex items-center justify-between gap-2">
            <div className="flex flex-1 gap-2">
              <label className="flex-1">
                <span className="mb-0.5 block text-[12.5px] font-medium">Job Name</span>
                <input
                  type="text"
                  value={jobName}
                  onChange={(e) => setJobName(e.target.value)}
                  className="w-full rounded-sm border px-2 py-1 text-[12px]"
                  style={{ borderColor: "var(--snv-border)", backgroundColor: "var(--snv-surface)" }}
                />
              </label>
              <label className="flex-1">
                <span className="mb-0.5 block text-[12.5px] font-medium">Description</span>
                <input
                  type="text"
                  value={description}
                  onChange={(e) => setDescription(e.target.value)}
                  placeholder="Optional batch description"
                  className="w-full rounded-sm border px-2 py-1 text-[12px]"
                  style={{ borderColor: "var(--snv-border)", backgroundColor: "var(--snv-surface)" }}
                />
              </label>
            </div>
            <div className="flex items-end gap-1 pt-4">
              <button
                type="button"
                onClick={() => void handleLoadSpj()}
                className="flex items-center gap-1 rounded-sm border px-2 py-1 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
                style={{ borderColor: "var(--snv-border)" }}
              >
                <FolderOpen className="h-3.5 w-3.5" />
                <span>Open .spj</span>
              </button>
              <button
                type="button"
                onClick={() => void handleSaveSpj()}
                className="flex items-center gap-1 rounded-sm border px-2 py-1 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
                style={{ borderColor: "var(--snv-border)" }}
              >
                <Save className="h-3.5 w-3.5" />
                <span>Save .spj</span>
              </button>
            </div>
          </div>

          {/* Script Paths */}
          <div>
            <div className="mb-1 flex items-center justify-between">
              <span className="text-[12.5px] font-semibold">Syntax Files (.sps) to Execute</span>
              <button
                type="button"
                onClick={() => void handleAddScript()}
                className="flex items-center gap-1 rounded-sm border px-2 py-0.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
                style={{ borderColor: "var(--snv-border)" }}
              >
                <Plus className="h-3 w-3" />
                <span>Add .sps File</span>
              </button>
            </div>
            <div
              className="max-h-24 overflow-y-auto rounded-sm border p-1.5"
              style={{ borderColor: "var(--snv-border)", backgroundColor: "var(--snv-surface-muted)" }}
            >
              {scriptPaths.length === 0 ? (
                <div className="text-[12.5px] text-[var(--snv-text-subtle)]">
                  Belum ada file .sps dipilih (Anda juga bisa menjalankan Inline Script di bawah).
                </div>
              ) : (
                scriptPaths.map((p, idx) => (
                  <div key={p} className="flex items-center justify-between gap-2 py-0.5 text-[12.5px]">
                    <span className="truncate font-mono">
                      {idx + 1}. {p}
                    </span>
                    <button
                      type="button"
                      onClick={() => setScriptPaths((prev) => prev.filter((x) => x !== p))}
                      className="text-red-600 dark:text-red-400 hover:underline"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                ))
              )}
            </div>
          </div>

          {/* Inline Script */}
          <div>
            <label className="mb-0.5 block text-[12.5px] font-semibold">
              Optional Inline Script (mendukung macro @param)
            </label>
            <textarea
              rows={3}
              value={inlineScript}
              onChange={(e) => setInlineScript(e.target.value)}
              placeholder="Contoh: TITLE 'Batch @cohort'."
              className="w-full rounded-sm border p-1.5 font-mono text-[13px]"
              style={{ borderColor: "var(--snv-border)", backgroundColor: "var(--snv-surface)" }}
            />
          </div>

          {/* Runtime Parameters (@symbol) */}
          <div>
            <div className="mb-1 flex items-center justify-between">
              <span className="text-[12.5px] font-semibold">
                Runtime Parameters (@key substitution)
              </span>
              <button
                type="button"
                onClick={() => setParams((prev) => [...prev, { key: "", value: "" }])}
                className="flex items-center gap-1 rounded-sm border px-2 py-0.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
                style={{ borderColor: "var(--snv-border)" }}
              >
                <Plus className="h-3 w-3" />
                <span>Add Parameter</span>
              </button>
            </div>
            <div className="space-y-1">
              {params.map((row, idx) => (
                <div key={idx} className="flex items-center gap-1.5">
                  <input
                    type="text"
                    value={row.key}
                    placeholder="key (tanpa @)"
                    onChange={(e) =>
                      setParams((prev) =>
                        prev.map((r, i) => (i === idx ? { ...r, key: e.target.value } : r)),
                      )
                    }
                    className="w-40 rounded-sm border px-2 py-1 font-mono text-[13px]"
                    style={{ borderColor: "var(--snv-border)", backgroundColor: "var(--snv-surface)" }}
                  />
                  <span>=</span>
                  <input
                    type="text"
                    value={row.value}
                    placeholder="nilai substitusi"
                    onChange={(e) =>
                      setParams((prev) =>
                        prev.map((r, i) => (i === idx ? { ...r, value: e.target.value } : r)),
                      )
                    }
                    className="flex-1 rounded-sm border px-2 py-1 font-mono text-[13px]"
                    style={{ borderColor: "var(--snv-border)", backgroundColor: "var(--snv-surface)" }}
                  />
                  <button
                    type="button"
                    onClick={() => setParams((prev) => prev.filter((_, i) => i !== idx))}
                    className="p-1 text-red-600 dark:text-red-400"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              ))}
            </div>
          </div>

          {/* Report Output Options */}
          <div className="grid grid-cols-3 gap-2">
            <label className="col-span-2">
              <span className="mb-0.5 block text-[12.5px] font-medium">Output Report File</span>
              <div className="flex gap-1">
                <input
                  type="text"
                  value={outputPath}
                  onChange={(e) => setOutputPath(e.target.value)}
                  placeholder="Optional report path (.html / .json / .txt)"
                  className="flex-1 rounded-sm border px-2 py-1 font-mono text-[13px]"
                  style={{ borderColor: "var(--snv-border)", backgroundColor: "var(--snv-surface)" }}
                />
                <button
                  type="button"
                  onClick={() => void handlePickOutput()}
                  className="rounded-sm border px-2 py-1 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
                  style={{ borderColor: "var(--snv-border)" }}
                >
                  Browse...
                </button>
              </div>
            </label>
            <label>
              <span className="mb-0.5 block text-[12.5px] font-medium">Format</span>
              <select
                value={outputFormat}
                onChange={(e) => setOutputFormat(e.target.value as BatchOutputFormat)}
                className="w-full rounded-sm border px-2 py-1 text-[12px]"
                style={{ borderColor: "var(--snv-border)", backgroundColor: "var(--snv-surface)" }}
              >
                <option value="html">HTML Report</option>
                <option value="json">JSON Report</option>
                <option value="text">Plain Text</option>
              </select>
            </label>
          </div>

          <label className="flex items-center gap-2 text-[13px]">
            <input
              type="checkbox"
              checked={stopOnError}
              onChange={(e) => setStopOnError(e.target.checked)}
            />
            <span>Hentikan job segera saat terjadi error pertama (Stop on Error)</span>
          </label>

          {error && (
            <div className="rounded-sm border border-red-400 bg-red-50 px-2.5 py-1.5 text-[13px] text-red-800 dark:border-red-800 dark:bg-red-950/70 dark:text-red-200">
              {error}
            </div>
          )}

          {report && (
            <div
              className="rounded-sm border p-2.5 text-[13px]"
              style={{
                borderColor: "var(--snv-border)",
                backgroundColor: "var(--snv-surface-muted)",
              }}
            >
              <div className="flex items-center gap-1.5 font-semibold text-emerald-700 dark:text-emerald-400">
                <CheckCircle2 className="h-4 w-4" />
                <span>
                  Job '{report.job_name}' selesai: {report.succeeded} sukses, {report.failed} gagal
                  ({report.duration_ms}ms)
                </span>
              </div>
              {report.output_file_written && (
                <div className="mt-1 font-mono text-[12.5px]">
                  Report disimpan: {report.output_file_written}
                </div>
              )}
              {report.errors.length > 0 && (
                <div className="mt-1 text-red-700">{report.errors.join("; ")}</div>
              )}
            </div>
          )}
        </div>

        <div
          className="flex items-center justify-end gap-2 border-t px-3.5 py-2.5"
          style={{ backgroundColor: "var(--snv-chrome-bg)", borderColor: "var(--snv-border)" }}
        >
          <button
            type="button"
            disabled={busy}
            onClick={() => void handleRun()}
            className="flex items-center gap-1.5 rounded-sm px-4 py-1 text-[12px] font-medium text-white disabled:opacity-50"
            style={{ backgroundColor: "var(--snv-accent)" }}
          >
            {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Play className="h-3.5 w-3.5" />}
            <span>Run Production Job</span>
          </button>
          <button
            type="button"
            onClick={() => setOpen(false)}
            className="rounded-sm border px-3 py-1 text-[12px] hover:bg-[var(--snv-chrome-hover)]"
            style={{ borderColor: "var(--snv-border)" }}
          >
            Close
          </button>
        </div>
      </div>
    </div>
  );
};
