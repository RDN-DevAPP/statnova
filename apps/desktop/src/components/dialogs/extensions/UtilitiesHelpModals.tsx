import React, { useEffect, useState } from "react";
import {
  Activity,
  BookOpen,
  DownloadCloud,
  FolderOpen,
  Keyboard,
  Layers,
  Scale,
  Sparkles,
  TableProperties,
  X,
} from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import {
  checkForStatNovaUpdate,
  getCheckUpdatesOnStartup,
  setCheckUpdatesOnStartup,
  type UpdateCheckResult,
} from "../../../lib/updater";
import { useAppStore } from "../../../store/useAppStore";
import type { EngineHealthReport, LogInfo } from "../../../types/ipc";

export const UtilitiesHelpModals: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  // Scoring Wizard state
  const [scoreTarget, setScoreTarget] = useState("SCORE_1");
  const [scoreFormula, setScoreFormula] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // Variable sets (local offline storage)
  const [setName, setSetName] = useState("Set1");
  const [selectedSetVars, setSelectedSetVars] = useState<string[]>([]);
  const [savedSets, setSavedSets] = useState<Record<string, string[]>>({});

  // Engine Health, Log Info & Updater
  const [health, setHealth] = useState<EngineHealthReport | null>(null);
  const [logInfo, setLogInfo] = useState<LogInfo | null>(null);
  const [updateRes, setUpdateRes] = useState<UpdateCheckResult | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [autoCheckStartup, setAutoCheckStartup] = useState(getCheckUpdatesOnStartup);

  useEffect(() => {
    if (activeDialog === "help_engine_health") {
      setHealth(null);
      setLogInfo(null);
      void tauriApi
        .getEngineHealth()
        .then(setHealth)
        .catch((e) => setError(extractErrorMessage(e)));
      void tauriApi
        .getLogInfo()
        .then(setLogInfo)
        .catch(() => {});
    }
    if (activeDialog === "help_check_updates") {
      setUpdateRes(null);
      setCheckingUpdate(true);
      void checkForStatNovaUpdate()
        .then(setUpdateRes)
        .finally(() => setCheckingUpdate(false));
    }
    if (activeDialog === "utilities_var_sets") {
      try {
        const raw = localStorage.getItem("statnova_var_sets");
        if (raw) setSavedSets(JSON.parse(raw) as Record<string, string[]>);
      } catch {
        // ignore storage errors
      }
    }
  }, [activeDialog]);

  const isKnown =
    activeDialog === "utilities_variables" ||
    activeDialog === "utilities_var_sets" ||
    activeDialog === "utilities_scoring" ||
    activeDialog === "help_docs" ||
    activeDialog === "help_shortcuts" ||
    activeDialog === "help_engine_health" ||
    activeDialog === "help_check_updates" ||
    activeDialog === "help_licenses";

  if (!isKnown) return null;

  const shell = (title: string, icon: React.ReactNode, body: React.ReactNode) => (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
      <div className="flex w-full max-w-2xl max-h-[85vh] flex-col rounded border border-slate-300 dark:border-slate-700 bg-white dark:bg-slate-900 text-slate-900 dark:text-slate-100 shadow-2xl overflow-hidden text-xs">
        <div className="flex items-center justify-between border-b border-slate-200 dark:border-slate-700 px-4 py-2.5 bg-slate-100 dark:bg-slate-800">
          <div className="flex items-center gap-2 font-semibold text-sm">
            {icon}
            <span>{title}</span>
          </div>
          <button type="button" onClick={closeDialog} className="p-1 rounded hover:bg-slate-200 dark:hover:bg-slate-700">
            <X className="h-4 w-4" />
          </button>
        </div>
        <div className="p-4 overflow-y-auto flex-1 space-y-3">{body}</div>
        <div className="flex justify-end border-t border-slate-200 dark:border-slate-700 px-4 py-2 bg-slate-50 dark:bg-slate-800/70">
          <button
            type="button"
            onClick={closeDialog}
            className="rounded bg-[#0F4C81] px-4 py-1 text-white hover:bg-[#0D3D68]"
          >
            Close
          </button>
        </div>
      </div>
    </div>
  );

  if (activeDialog === "utilities_variables") {
    return shell(
      "Utilities: Variable Metadata Inspector",
      <TableProperties className="h-4 w-4 text-[var(--snv-accent-text)]" />,
      variables.length === 0 ? (
        <div className="text-slate-600 dark:text-slate-300">Dataset aktif belum memiliki variabel.</div>
      ) : (
        <table className="w-full border-collapse text-[13px]">
          <thead>
            <tr className="bg-slate-100 dark:bg-slate-800 text-left">
              <th className="border px-2 py-1">Name</th>
              <th className="border px-2 py-1">Type</th>
              <th className="border px-2 py-1">Measure</th>
              <th className="border px-2 py-1">Label</th>
            </tr>
          </thead>
          <tbody>
            {variables.map((v) => (
              <tr key={v.name}>
                <td className="border px-2 py-1 font-mono font-medium">{v.name}</td>
                <td className="border px-2 py-1">{v.var_type.kind}</td>
                <td className="border px-2 py-1 uppercase">{v.measure}</td>
                <td className="border px-2 py-1">{v.label ?? "—"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      ),
    );
  }

  if (activeDialog === "utilities_var_sets") {
    const saveSet = () => {
      if (!setName.trim() || selectedSetVars.length === 0) return;
      const next = { ...savedSets, [setName.trim()]: selectedSetVars };
      setSavedSets(next);
      try {
        localStorage.setItem("statnova_var_sets", JSON.stringify(next));
      } catch {
        // ignore
      }
      pushToast(`Variable Set '${setName.trim()}' disimpan (${selectedSetVars.length} variabel)`, "info");
    };
    return shell(
      "Define / Use Variable Sets",
      <Layers className="h-4 w-4 text-[#0F766E]" />,
      <div className="space-y-3">
        <div className="flex gap-2">
          <input
            type="text"
            value={setName}
            onChange={(e) => setSetName(e.target.value)}
            placeholder="Set Name"
            className="border rounded px-2 py-1 flex-1 bg-white dark:bg-slate-800"
          />
          <button
            type="button"
            onClick={saveSet}
            className="rounded bg-[#0F766E] px-3 py-1 text-white hover:bg-[#0B5E57]"
          >
            Save Set
          </button>
        </div>
        <div className="max-h-40 overflow-y-auto border rounded p-2 grid grid-cols-3 gap-1">
          {variables.map((v) => (
            <label key={v.name} className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={selectedSetVars.includes(v.name)}
                onChange={(e) =>
                  setSelectedSetVars((prev) =>
                    e.target.checked ? [...prev, v.name] : prev.filter((x) => x !== v.name),
                  )
                }
              />
              <span className="truncate">{v.name}</span>
            </label>
          ))}
        </div>
        <div className="space-y-1">
          <div className="font-semibold">Saved Variable Sets:</div>
          {Object.entries(savedSets).length === 0 ? (
            <div className="text-slate-600 dark:text-slate-300">Belum ada Variable Set tersimpan.</div>
          ) : (
            Object.entries(savedSets).map(([k, vs]) => (
              <div key={k} className="flex items-center justify-between border rounded px-2 py-1">
                <span>
                  <b>{k}</b>: {vs.join(", ")}
                </span>
                <button
                  type="button"
                  onClick={() => {
                    const copy = { ...savedSets };
                    delete copy[k];
                    setSavedSets(copy);
                    localStorage.setItem("statnova_var_sets", JSON.stringify(copy));
                  }}
                  className="text-red-500 hover:underline"
                >
                  Delete
                </button>
              </div>
            ))
          )}
        </div>
      </div>,
    );
  }

  if (activeDialog === "utilities_scoring") {
    const runScoring = async () => {
      if (!scoreTarget.trim() || !scoreFormula.trim()) return;
      setBusy(true);
      setError(null);
      try {
        await tauriApi.transformComputeVariable({
          target_variable: scoreTarget.trim(),
          expression: scoreFormula.trim(),
          target_label: "Scored Model Output",
          target_type: null,
          if_condition: null,
          random_seed: null,
        });
        pushToast(`Scoring Wizard selesai -> kolom '${scoreTarget.trim()}' dibuat`, "info");
        closeDialog();
      } catch (err) {
        setError(extractErrorMessage(err));
      } finally {
        setBusy(false);
      }
    };
    return shell(
      "Scoring Wizard (Model / Formula Evaluation)",
      <Sparkles className="h-4 w-4 text-[var(--snv-accent-text)]" />,
      <div className="space-y-3">
        <p className="text-slate-600 dark:text-slate-400">
          Evaluasi persamaan skor/model prediksi terhadap seluruh baris dataset aktif dan simpan ke
          variabel baru (mendukung Undo/Redo).
        </p>
        <label className="flex flex-col gap-1">
          <span className="font-medium">Target Score Variable:</span>
          <input
            type="text"
            value={scoreTarget}
            onChange={(e) => setScoreTarget(e.target.value)}
            className="border rounded px-2 py-1 font-mono bg-white dark:bg-slate-800"
          />
        </label>
        <label className="flex flex-col gap-1">
          <span className="font-medium">Scoring Expression (e.g. 1 / (1 + EXP(-(0.5 + 0.8*x1)))):</span>
          <textarea
            rows={3}
            value={scoreFormula}
            onChange={(e) => setScoreFormula(e.target.value)}
            placeholder="0.25 + 1.4 * x1 - 0.3 * x2"
            className="border rounded p-2 font-mono bg-white dark:bg-slate-800"
          />
        </label>
        {error && <div className="rounded border border-red-300 bg-red-50 p-2 text-red-800 dark:border-red-800 dark:bg-red-950/70 dark:text-red-200">{error}</div>}
        <button
          type="button"
          disabled={busy || !scoreTarget.trim() || !scoreFormula.trim()}
          onClick={() => void runScoring()}
          className="rounded bg-[#0F766E] px-4 py-1.5 text-white font-medium hover:bg-[#0B5E57] disabled:opacity-50"
        >
          {busy ? "Scoring..." : "Apply Scoring Model"}
        </button>
      </div>,
    );
  }

  if (activeDialog === "help_docs") {
    return shell(
      "StatNova Offline Documentation",
      <BookOpen className="h-4 w-4 text-[var(--snv-accent-text)]" />,
      <div className="space-y-2.5 leading-relaxed">
        <p>
          <b>StatNova</b> adalah suite analisis statistik desktop + CLI 100% offline dengan engine Pure Rust
          (95 prosedur statistik terintegrasi penuh lintas <code>stat-base</code>, <code>stat-glm</code>,{" "}
          <code>stat-ml</code>, dan <code>stat-addons</code>).
        </p>
        <div className="font-semibold">Alur Kerja Cepat:</div>
        <ul className="list-disc pl-5 space-y-1">
          <li>
            <b>Data Editor:</b> Buka file <code>.sav/.zsav/.por/.csv/.xlsx/.dta/.sas7bdat/.parquet/.snv</code>,
            kelola metadata di Variable View, lalu gunakan <code>Transform</code> &amp; <code>Data</code>.
          </li>
          <li>
            <b>Analyze &amp; Graphs:</b> Seluruh prosedur menghasilkan Pivot Table APA/SPSS dan grafik interaktif
            Apache ECharts. Double-click tabel untuk Pivot Editor atau double-click grafik untuk Chart Editor.
          </li>
          <li>
            <b>Syntax &amp; CLI:</b> Klik <code>Paste</code> pada dialog mana pun untuk menghasilkan sintaks SPSS
            (<code>.sps</code>), atau jalankan batch lewat <code>statnova run script.sps</code>.
          </li>
          <li>
            <b>Lokasi Log Lintas OS:</b> Windows <code>%LOCALAPPDATA%\com.statnova.desktop\logs\</code>,
            macOS <code>~/Library/Logs/com.statnova.desktop/</code>, Linux <code>~/.local/share/com.statnova.desktop/logs/</code>.
            Panduan lengkap tersedia di <code>docs/USER_GUIDE.md</code>.
          </li>
        </ul>
      </div>,
    );
  }

  if (activeDialog === "help_check_updates") {
    return shell(
      "Check for Updates",
      <DownloadCloud className="h-4 w-4 text-[var(--snv-accent-text)]" />,
      <div className="space-y-3">
        <div className="rounded border border-slate-200 dark:border-slate-700 p-3 bg-slate-50 dark:bg-slate-800/50">
          {checkingUpdate ? (
            <div className="text-slate-600 dark:text-slate-300">Memeriksa pembaruan di GitHub Releases...</div>
          ) : updateRes ? (
            <div className="space-y-2">
              <div className="font-semibold">{updateRes.message}</div>
              {updateRes.body && (
                <pre className="whitespace-pre-wrap text-[12.5px] bg-white dark:bg-slate-900 text-slate-900 dark:text-slate-100 border rounded p-2 max-h-40 overflow-y-auto">
                  {updateRes.body}
                </pre>
              )}
              {updateRes.status === "available" && updateRes.installAndRelaunch && (
                <button
                  type="button"
                  onClick={() => void updateRes.installAndRelaunch?.()}
                  className="rounded bg-[#0F766E] px-3 py-1 text-white font-medium hover:bg-[#0B5E57]"
                >
                  Download, Install &amp; Relaunch
                </button>
              )}
            </div>
          ) : null}
        </div>
        <div className="flex items-center justify-between">
          <label className="flex items-center gap-2">
            <input
              type="checkbox"
              checked={autoCheckStartup}
              onChange={(e) => {
                setAutoCheckStartup(e.target.checked);
                setCheckUpdatesOnStartup(e.target.checked);
              }}
            />
            <span>Periksa pembaruan otomatis saat startup (opsional)</span>
          </label>
          <button
            type="button"
            disabled={checkingUpdate}
            onClick={() => {
              setCheckingUpdate(true);
              void checkForStatNovaUpdate()
                .then(setUpdateRes)
                .finally(() => setCheckingUpdate(false));
            }}
            className="rounded border border-slate-300 dark:border-slate-600 px-3 py-1 hover:bg-slate-100 dark:hover:bg-slate-800"
          >
            Check Again
          </button>
        </div>
      </div>,
    );
  }

  if (activeDialog === "help_licenses") {
    const coreComponents = [
      ["StatNova", "1.0.4", "MIT (© 2026 M. Riduan / RDN-devApp)"],
      ["Polars", "0.55", "MIT"],
      ["nalgebra", "0.33", "Apache-2.0"],
      ["statrs", "0.18", "MIT"],
      ["rayon", "1.10", "MIT OR Apache-2.0"],
      ["Tauri v2", "2.x", "MIT OR Apache-2.0"],
      ["React / TypeScript", "19 / 5.8", "MIT / Apache-2.0"],
      ["AG Grid Community", "37.x", "MIT"],
      ["CodeMirror 6", "6.x", "MIT"],
      ["Apache ECharts", "5/6.x", "Apache-2.0"],
      ["Lucide Icons / Tailwind CSS", "0.511 / 4.x", "ISC / MIT"],
    ];
    return shell(
      "Open-Source Licenses & Third-Party Notices",
      <Scale className="h-4 w-4 text-[#0F766E]" />,
      <div className="space-y-2.5">
        <p className="text-slate-600 dark:text-slate-400">
          StatNova berlisensi <b>MIT</b> dan dibangun di atas pustaka open-source permisif. Daftar lengkap
          seluruh dependensi Rust &amp; NPM tersedia pada file <code>THIRD_PARTY_NOTICES.md</code> di paket
          distribusi.
        </p>
        <table className="w-full border-collapse text-[13px]">
          <thead>
            <tr className="bg-slate-100 dark:bg-slate-800 text-left">
              <th className="border px-2 py-1">Component</th>
              <th className="border px-2 py-1">Version</th>
              <th className="border px-2 py-1">License</th>
            </tr>
          </thead>
          <tbody>
            {coreComponents.map(([name, ver, lic]) => (
              <tr key={name}>
                <td className="border px-2 py-1 font-medium">{name}</td>
                <td className="border px-2 py-1 font-mono">{ver}</td>
                <td className="border px-2 py-1">{lic}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>,
    );
  }

  if (activeDialog === "help_shortcuts") {
    const rows = [
      ["Ctrl+N", "New Dataset"],
      ["Ctrl+O", "Open Data File"],
      ["Ctrl+S / Ctrl+Shift+S", "Save / Save As"],
      ["Ctrl+Z / Ctrl+Y", "Undo / Redo (Data, Transform, Pivot, Chart)"],
      ["Ctrl+C / Ctrl+V / Ctrl+X", "Copy / Paste / Cut Cells"],
      ["Ctrl+F / Ctrl+H", "Find / Replace in Dataset"],
      ["Ctrl+G", "Go to Case"],
      ["Ctrl+R (Syntax Editor)", "Run Selected / Current Syntax Command"],
      ["Shift+Enter (Workbook)", "Execute Active Workbook Syntax Cell"],
      ["Double-Click Pivot / Chart", "Open Interactive Pivot Table / Chart Editor"],
    ];
    return shell(
      "Keyboard Shortcuts",
      <Keyboard className="h-4 w-4 text-[var(--snv-accent-text)]" />,
      <table className="w-full border-collapse">
        <tbody>
          {rows.map(([k, desc]) => (
            <tr key={k}>
              <td className="border px-2.5 py-1 font-mono font-semibold w-52 bg-slate-50 dark:bg-slate-800">{k}</td>
              <td className="border px-2.5 py-1">{desc}</td>
            </tr>
          ))}
        </tbody>
      </table>,
    );
  }

  return shell(
    "Engine Health & Runtime Diagnostics",
    <Activity className="h-4 w-4 text-[#0F766E]" />,
    health ? (
      <div className="space-y-2">
        <div className="grid grid-cols-2 gap-2">
          <div className="border rounded p-2">
            <div className="text-slate-600 dark:text-slate-300">Engine Version</div>
            <div className="font-mono font-semibold text-sm">StatNova v{health.app_version}</div>
          </div>
          <div className="border rounded p-2">
            <div className="text-slate-600 dark:text-slate-300">Total Registered Procedures</div>
            <div className="font-mono font-semibold text-sm">{health.total_procedures}</div>
          </div>
          <div className="border rounded p-2">
            <div className="text-slate-600 dark:text-slate-300">Breakdown (Base / GLM / ML / Add-ons)</div>
            <div className="font-mono font-semibold">
              {health.base_procedures} / {health.glm_procedures} / {health.ml_procedures} /{" "}
              {health.addons_procedures}
            </div>
          </div>
          <div className="border rounded p-2">
            <div className="text-slate-600 dark:text-slate-300">Open Datasets</div>
            <div className="font-mono font-semibold">{health.open_datasets}</div>
          </div>
        </div>
        <div className="border rounded p-2 space-y-1">
          <div className="font-semibold">External Script Runtimes (Optional Bridge):</div>
          <div>
            Python 3:{" "}
            <span className="font-mono">
              {health.runtimes.python3.available
                ? `OK (${health.runtimes.python3.version ?? health.runtimes.python3.resolved_path})`
                : "Not configured (optional)"}
            </span>
          </div>
          <div>
            R (Rscript):{" "}
            <span className="font-mono">
              {health.runtimes.r.available
                ? `OK (${health.runtimes.r.version ?? health.runtimes.r.resolved_path})`
                : "Not configured (optional)"}
            </span>
          </div>
        </div>
        {logInfo && (
          <div className="border rounded p-2 space-y-1.5">
            <div className="flex items-center justify-between">
              <span className="font-semibold">Persistent Application Logs:</span>
              <button
                type="button"
                onClick={() => void tauriApi.openLogDirectory()}
                className="flex items-center gap-1 rounded border border-slate-300 dark:border-slate-600 px-2 py-0.5 hover:bg-slate-100 dark:hover:bg-slate-800"
              >
                <FolderOpen className="h-3.5 w-3.5" />
                <span>Open Log Folder</span>
              </button>
            </div>
            <div className="font-mono text-[12.5px] break-all text-slate-600 dark:text-slate-400">
              {logInfo.latest_log_file ?? logInfo.log_dir}
            </div>
          </div>
        )}
      </div>
    ) : (
      <div className="text-slate-600 dark:text-slate-300">Checking engine health...</div>
    ),
  );
};
