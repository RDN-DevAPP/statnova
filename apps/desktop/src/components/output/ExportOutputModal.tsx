import React, { useState } from "react";
import { CheckCircle2, Download, Loader2, X } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../lib/tauriApi";
import { useAppStore } from "../../store/useAppStore";
import type {
  ExportFormat,
  ExportOptions,
  ExportSummary,
  TableStylePreset,
} from "../../types/ipc";

interface ExportOutputModalProps {
  selectedIds: string[];
}

export const ExportOutputModal: React.FC<ExportOutputModalProps> = ({ selectedIds }) => {
  const open = useAppStore((s) => s.exportOutputModalOpen);
  const setOpen = useAppStore((s) => s.setExportOutputModalOpen);
  const activeDoc = useAppStore((s) => s.outputSnapshot?.active_document);
  const pushToast = useAppStore((s) => s.pushToast);

  const [format, setFormat] = useState<ExportFormat>("docx");
  const [scopeKind, setScopeKind] = useState<"all_visible" | "all_including_hidden" | "selected">(
    "all_visible",
  );
  const [styleOverride, setStyleOverride] = useState<"" | TableStylePreset>("");
  const [includeNotes, setIncludeNotes] = useState(true);
  const [includeSyntax, setIncludeSyntax] = useState(true);
  const [oneSheetPerTable, setOneSheetPerTable] = useState(false);
  const [path, setPath] = useState("");
  const [busy, setBusy] = useState(false);
  const [summary, setSummary] = useState<ExportSummary | null>(null);
  const [error, setError] = useState<string | null>(null);

  if (!open) return null;

  const handleBrowse = async () => {
    const stem = (activeDoc?.title ?? "StatNova_Output").replace(/\.[^.]+$/, "");
    const picked = await tauriApi.pickExportOutputFile(format, stem);
    if (picked) setPath(picked);
  };

  const handleExport = async () => {
    setError(null);
    setSummary(null);
    let targetPath = path.trim();
    if (!targetPath) {
      const stem = (activeDoc?.title ?? "StatNova_Output").replace(/\.[^.]+$/, "");
      const picked = await tauriApi.pickExportOutputFile(format, stem);
      if (!picked) return;
      targetPath = picked;
      setPath(picked);
    }

    const options: ExportOptions = {
      scope:
        scopeKind === "selected" && selectedIds.length > 0
          ? { kind: "selected_nodes", ids: selectedIds }
          : scopeKind === "all_including_hidden"
            ? { kind: "all_including_hidden" }
            : { kind: "all_visible" },
      style_override: styleOverride || null,
      include_notes: includeNotes,
      include_syntax_cells: includeSyntax,
      one_sheet_per_table: oneSheetPerTable,
      document_title: null,
    };

    setBusy(true);
    try {
      const res = await tauriApi.exportOutputDocument(targetPath, format, options);
      setSummary(res);
      pushToast(`Export ${format.toUpperCase()} selesai (${res.tables_exported} tabel)`, "info");
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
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
            <Download className="h-4 w-4 text-[#0F766E]" />
            <span>Export Output Document (Pure Rust)</span>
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
          <div className="grid grid-cols-2 gap-3">
            <label className="block">
              <span className="mb-1 block text-[12.5px] font-semibold">Export Format</span>
              <select
                value={format}
                onChange={(e) => setFormat(e.target.value as ExportFormat)}
                className="w-full rounded-sm border px-2 py-1"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              >
                <option value="docx">Microsoft Word (.docx — APA OOXML)</option>
                <option value="xlsx">Microsoft Excel (.xlsx — Real Numbers)</option>
                <option value="pdf">Adobe PDF (.pdf — Vector A4 Multi-Page)</option>
                <option value="html">Rich HTML (.html — Inline APA CSS)</option>
                <option value="latex">LaTeX (.tex — booktabs + threeparttable)</option>
                <option value="markdown">Markdown (.md)</option>
                <option value="text">Plain Text ASCII (.txt)</option>
                <option value="json">Structured JSON (.json)</option>
                <option value="snvo">StatNova Native Output (.snvo)</option>
              </select>
            </label>

            <label className="block">
              <span className="mb-1 block text-[12.5px] font-semibold">TableLook Style Override</span>
              <select
                value={styleOverride}
                onChange={(e) => setStyleOverride(e.target.value as "" | TableStylePreset)}
                className="w-full rounded-sm border px-2 py-1"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              >
                <option value="">Keep each table&apos;s own style</option>
                <option value="apa_style">APA Style (7th Ed.)</option>
                <option value="spss_classic">SPSS Classic</option>
                <option value="compact">Compact</option>
                <option value="academic">Academic Journal</option>
              </select>
            </label>
          </div>

          {/* Scope */}
          <div
            className="space-y-1 rounded-sm border p-2.5"
            style={{ borderColor: "var(--snv-border)" }}
          >
            <div className="text-[12.5px] font-semibold">Objects to Export</div>
            <label className="flex items-center gap-2">
              <input
                type="radio"
                checked={scopeKind === "all_visible"}
                onChange={() => setScopeKind("all_visible")}
              />
              <span>All visible objects</span>
            </label>
            <label className="flex items-center gap-2">
              <input
                type="radio"
                checked={scopeKind === "all_including_hidden"}
                onChange={() => setScopeKind("all_including_hidden")}
              />
              <span>All objects (including hidden)</span>
            </label>
            <label className="flex items-center gap-2">
              <input
                type="radio"
                disabled={selectedIds.length === 0}
                checked={scopeKind === "selected"}
                onChange={() => setScopeKind("selected")}
              />
              <span className={selectedIds.length === 0 ? "opacity-50" : ""}>
                Selected objects only ({selectedIds.length} dipilih)
              </span>
            </label>
          </div>

          <div className="space-y-1">
            <label className="flex items-center gap-2">
              <input
                type="checkbox"
                checked={includeNotes}
                onChange={(e) => setIncludeNotes(e.target.checked)}
              />
              <span>Include Notes & Workbook Research Notes</span>
            </label>
            <label className="flex items-center gap-2">
              <input
                type="checkbox"
                checked={includeSyntax}
                onChange={(e) => setIncludeSyntax(e.target.checked)}
              />
              <span>Include Workbook Syntax cells</span>
            </label>
            {format === "xlsx" && (
              <label className="flex items-center gap-2">
                <input
                  type="checkbox"
                  checked={oneSheetPerTable}
                  onChange={(e) => setOneSheetPerTable(e.target.checked)}
                />
                <span>One worksheet per Pivot Table (instead of single &quot;Output&quot; sheet)</span>
              </label>
            )}
          </div>

          {/* Destination file path */}
          <label className="block">
            <span className="mb-1 block text-[12.5px] font-semibold">Destination File</span>
            <div className="flex gap-1.5">
              <input
                type="text"
                value={path}
                onChange={(e) => setPath(e.target.value)}
                placeholder={`Pilih lokasi file .${format}...`}
                className="flex-1 rounded-sm border px-2 py-1 font-mono text-[13px]"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
              <button
                type="button"
                onClick={() => void handleBrowse()}
                className="rounded-sm border px-2.5 py-1 text-[13px] hover:bg-[var(--snv-chrome-hover)]"
                style={{ borderColor: "var(--snv-border)" }}
              >
                Browse...
              </button>
            </div>
          </label>

          {error && (
            <div className="rounded-sm border border-red-400 bg-red-50 px-2.5 py-1.5 text-[13px] text-red-800 dark:border-red-800 dark:bg-red-950/70 dark:text-red-200">
              {error}
            </div>
          )}

          {summary && (
            <div className="flex items-center gap-1.5 rounded-sm border border-emerald-400 bg-emerald-50 px-2.5 py-1.5 text-[13px] text-emerald-900 dark:border-emerald-800 dark:bg-emerald-950/70 dark:text-emerald-200">
              <CheckCircle2 className="h-4 w-4 shrink-0" />
              <span>
                Berhasil mengekspor {summary.tables_exported} tabel ({summary.bytes_written} bytes)
                ke <code>{summary.path}</code>
              </span>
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
            onClick={() => void handleExport()}
            className="flex items-center gap-1.5 rounded-sm px-4 py-1 text-[12px] font-medium text-white disabled:opacity-50"
            style={{ backgroundColor: "var(--snv-accent)" }}
          >
            {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Download className="h-3.5 w-3.5" />}
            <span>Export</span>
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
