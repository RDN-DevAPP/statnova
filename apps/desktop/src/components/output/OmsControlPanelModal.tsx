import React, { useEffect, useState } from "react";
import { CheckCircle2, Loader2, Play, Plus, Radio, Trash2, X } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../lib/tauriApi";
import { useAppStore } from "../../store/useAppStore";
import type { ExportFormat, OmsFlushReport, OmsRule, OmsRuleView } from "../../types/ipc";

export const OmsControlPanelModal: React.FC = () => {
  const open = useAppStore((s) => s.omsModalOpen);
  const setOpen = useAppStore((s) => s.setOmsModalOpen);
  const pushToast = useAppStore((s) => s.pushToast);

  const [rules, setRules] = useState<OmsRuleView[]>([]);
  const [name, setName] = useState("Auto-Export Tables");
  const [commandsText, setCommandsText] = useState("");
  const [subtypesText, setSubtypesText] = useState("PivotTable");
  const [format, setFormat] = useState<ExportFormat>("docx");
  const [destPath, setDestPath] = useState("");
  const [excludeViewer, setExcludeViewer] = useState(false);
  const [busy, setBusy] = useState(false);
  const [flushReports, setFlushReports] = useState<OmsFlushReport[]>([]);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setError(null);
    setFlushReports([]);
    void tauriApi
      .omsListRules()
      .then(setRules)
      .catch((e) => setError(extractErrorMessage(e)));
  }, [open]);

  if (!open) return null;

  const handleBrowse = async () => {
    const picked = await tauriApi.pickExportOutputFile(format, "oms_output");
    if (picked) setDestPath(picked);
  };

  const handleAddRule = async () => {
    setError(null);
    if (!destPath.trim()) {
      setError("Pilih file tujuan ekspor OMS terlebih dahulu.");
      return;
    }
    const rule: OmsRule = {
      id: crypto.randomUUID(),
      name: name.trim() || "OMS Rule",
      enabled: true,
      command_filter: commandsText
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean),
      subtype_filter: subtypesText
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean),
      destination_format: format,
      destination_path: destPath.trim(),
      exclude_from_viewer: excludeViewer,
    };
    setBusy(true);
    try {
      const updated = await tauriApi.omsUpsertRule(rule);
      setRules(updated);
      setDestPath("");
      pushToast(`OMS rule '${rule.name}' aktif`, "info");
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const handleToggle = async (rule: OmsRule) => {
    try {
      const updated = await tauriApi.omsUpsertRule({ ...rule, enabled: !rule.enabled });
      setRules(updated);
    } catch (err) {
      setError(extractErrorMessage(err));
    }
  };

  const handleDelete = async (ruleId: string) => {
    try {
      const updated = await tauriApi.omsDeleteRule(ruleId);
      setRules(updated);
    } catch (err) {
      setError(extractErrorMessage(err));
    }
  };

  const handleFlushAll = async () => {
    setError(null);
    setBusy(true);
    try {
      const reports = await tauriApi.omsFlushAll();
      setFlushReports(reports);
      const updated = await tauriApi.omsListRules();
      setRules(updated);
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-3">
      <div
        className="flex max-h-[90vh] w-full max-w-[700px] flex-col rounded-sm border shadow-xl"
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
            <Radio className="h-4 w-4 text-[var(--snv-accent)]" />
            <span>Output Management System (OMS) Control Panel</span>
          </div>
          <button
            type="button"
            onClick={() => setOpen(false)}
            className="rounded-sm p-0.5 hover:bg-[var(--snv-chrome-hover)]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="flex-1 space-y-3 overflow-y-auto p-3.5 text-[12px]">
          <p className="text-[13px]" style={{ color: "var(--snv-text-muted)" }}>
            Tangkap otomatis tabel & output dari eksekusi sintaks/prosedur dan rutekan langsung ke
            file <code>.docx</code>, <code>.xlsx</code>, <code>.pdf</code>, <code>.html</code>,
            atau <code>.tex</code>.
          </p>

          {/* Add New Rule Form */}
          <div
            className="space-y-2 rounded-sm border p-2.5"
            style={{
              backgroundColor: "var(--snv-surface-muted)",
              borderColor: "var(--snv-border)",
            }}
          >
            <div className="text-[12.5px] font-semibold">Add OMS Routing Rule</div>
            <div className="grid grid-cols-3 gap-2">
              <label>
                <span className="mb-0.5 block text-xs">Rule Name</span>
                <input
                  type="text"
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  className="w-full rounded-sm border px-2 py-1 text-[13px]"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </label>
              <label>
                <span className="mb-0.5 block text-xs">Command Filter (kosong=semua)</span>
                <input
                  type="text"
                  value={commandsText}
                  onChange={(e) => setCommandsText(e.target.value)}
                  placeholder="DESCRIPTIVES, REGRESSION"
                  className="w-full rounded-sm border px-2 py-1 text-[13px]"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </label>
              <label>
                <span className="mb-0.5 block text-xs">Subtype Filter</span>
                <input
                  type="text"
                  value={subtypesText}
                  onChange={(e) => setSubtypesText(e.target.value)}
                  placeholder="PivotTable, Notes, TextBlock"
                  className="w-full rounded-sm border px-2 py-1 text-[13px]"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </label>
            </div>

            <div className="grid grid-cols-12 items-end gap-2">
              <label className="col-span-3">
                <span className="mb-0.5 block text-xs">Format</span>
                <select
                  value={format}
                  onChange={(e) => setFormat(e.target.value as ExportFormat)}
                  className="w-full rounded-sm border px-1.5 py-1 text-[13px]"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                >
                  <option value="docx">Word (.docx)</option>
                  <option value="xlsx">Excel (.xlsx)</option>
                  <option value="pdf">PDF (.pdf)</option>
                  <option value="html">HTML (.html)</option>
                  <option value="latex">LaTeX (.tex)</option>
                  <option value="markdown">Markdown (.md)</option>
                  <option value="json">JSON (.json)</option>
                </select>
              </label>
              <label className="col-span-7">
                <span className="mb-0.5 block text-xs">Destination File</span>
                <div className="flex gap-1">
                  <input
                    type="text"
                    value={destPath}
                    onChange={(e) => setDestPath(e.target.value)}
                    placeholder="Path tujuan file output..."
                    className="flex-1 rounded-sm border px-2 py-1 font-mono text-[12.5px]"
                    style={{
                      backgroundColor: "var(--snv-surface)",
                      borderColor: "var(--snv-border)",
                    }}
                  />
                  <button
                    type="button"
                    onClick={() => void handleBrowse()}
                    className="rounded-sm border px-2 py-1 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
                    style={{ borderColor: "var(--snv-border)" }}
                  >
                    Browse
                  </button>
                </div>
              </label>
              <div className="col-span-2">
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleAddRule()}
                  className="flex w-full items-center justify-center gap-1 rounded-sm px-2 py-1 text-[13px] font-medium text-white"
                  style={{ backgroundColor: "var(--snv-accent)" }}
                >
                  <Plus className="h-3.5 w-3.5" />
                  <span>Add</span>
                </button>
              </div>
            </div>

            <label className="flex items-center gap-2 text-[12.5px]">
              <input
                type="checkbox"
                checked={excludeViewer}
                onChange={(e) => setExcludeViewer(e.target.checked)}
              />
              <span>Exclude captured output from Viewer (sembunyikan dari Output Viewer)</span>
            </label>
          </div>

          {/* Active Rules Table */}
          <div>
            <div className="mb-1 text-[12.5px] font-semibold">Active OMS Requests ({rules.length})</div>
            <div className="overflow-x-auto rounded-sm border" style={{ borderColor: "var(--snv-border)" }}>
              <table className="w-full border-collapse text-[12.5px]">
                <thead>
                  <tr style={{ backgroundColor: "var(--snv-header-bg)" }}>
                    <th className="border-b px-2 py-1 text-left" style={{ borderColor: "var(--snv-border)" }}>
                      Active
                    </th>
                    <th className="border-b px-2 py-1 text-left" style={{ borderColor: "var(--snv-border)" }}>
                      Name & Filter
                    </th>
                    <th className="border-b px-2 py-1 text-left" style={{ borderColor: "var(--snv-border)" }}>
                      Destination
                    </th>
                    <th className="border-b px-2 py-1 text-right" style={{ borderColor: "var(--snv-border)" }}>
                      Buffered
                    </th>
                    <th className="border-b px-2 py-1 text-center" style={{ borderColor: "var(--snv-border)" }}>
                      Del
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {rules.length === 0 ? (
                    <tr>
                      <td colSpan={5} className="p-2.5 text-center text-[var(--snv-text-subtle)]">
                        Belum ada rule OMS aktif.
                      </td>
                    </tr>
                  ) : (
                    rules.map(({ rule, buffered_count }) => (
                      <tr key={rule.id} className="border-t" style={{ borderColor: "var(--snv-border-subtle)" }}>
                        <td className="px-2 py-1">
                          <input
                            type="checkbox"
                            checked={rule.enabled}
                            onChange={() => void handleToggle(rule)}
                          />
                        </td>
                        <td className="px-2 py-1">
                          <div className="font-semibold">{rule.name}</div>
                          <div className="text-xs text-[var(--snv-text-muted)]">
                            Cmd: {rule.command_filter.length ? rule.command_filter.join(", ") : "ALL"} ·
                            Sub: {rule.subtype_filter.length ? rule.subtype_filter.join(", ") : "ALL"}
                          </div>
                        </td>
                        <td className="max-w-[220px] truncate px-2 py-1 font-mono text-xs">
                          [{rule.destination_format.toUpperCase()}] {rule.destination_path}
                        </td>
                        <td className="px-2 py-1 text-right font-mono">{buffered_count}</td>
                        <td className="px-2 py-1 text-center">
                          <button
                            type="button"
                            onClick={() => void handleDelete(rule.id)}
                            className="text-red-600 dark:text-red-400 hover:underline"
                          >
                            <Trash2 className="inline h-3.5 w-3.5" />
                          </button>
                        </td>
                      </tr>
                    ))
                  )}
                </tbody>
              </table>
            </div>
          </div>

          {error && (
            <div className="rounded-sm border border-red-400 bg-red-50 px-2.5 py-1.5 text-[13px] text-red-800 dark:border-red-800 dark:bg-red-950/70 dark:text-red-200">
              {error}
            </div>
          )}

          {flushReports.length > 0 && (
            <div className="space-y-1 rounded-sm border border-emerald-400 bg-emerald-50 p-2 text-[12.5px] text-emerald-900 dark:border-emerald-800 dark:bg-emerald-950/70 dark:text-emerald-200">
              {flushReports.map((r) => (
                <div key={r.rule_id} className="flex items-center gap-1.5">
                  <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />
                  <span>
                    Flushed <strong>{r.rule_name}</strong> ({r.outputs_flushed} output,{" "}
                    {r.bytes_written} bytes) → <code>{r.destination_path}</code>
                  </span>
                </div>
              ))}
            </div>
          )}
        </div>

        <div
          className="flex items-center justify-between border-t px-3.5 py-2.5"
          style={{ backgroundColor: "var(--snv-chrome-bg)", borderColor: "var(--snv-border)" }}
        >
          <button
            type="button"
            disabled={busy || rules.length === 0}
            onClick={() => void handleFlushAll()}
            className="flex items-center gap-1.5 rounded-sm px-3.5 py-1 text-[12px] font-medium text-white disabled:opacity-45"
            style={{ backgroundColor: "#0F766E" }}
          >
            {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Play className="h-3.5 w-3.5" />}
            <span>Flush All Rules Now (OMSEND)</span>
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
