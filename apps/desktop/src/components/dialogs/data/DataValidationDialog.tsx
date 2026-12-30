import React, { useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { CrossVarRule, SingleVarRule, ValidationReport } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";

export const DataValidationDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const [idVar, setIdVar] = useState("");
  const [maxMissPct, setMaxMissPct] = useState("50");
  const [checkConst, setCheckConst] = useState(true);
  const [indicatorVar, setIndicatorVar] = useState("RuleViolations");

  const [singleRules, setSingleRules] = useState<SingleVarRule[]>([]);
  const [srVar, setSrVar] = useState("");
  const [srMin, setSrMin] = useState("");
  const [srMax, setSrMax] = useState("");
  const [srDisallowMiss, setSrDisallowMiss] = useState(false);

  const [crossRules, setCrossRules] = useState<CrossVarRule[]>([]);
  const [crName, setCrName] = useState("");
  const [crExpr, setCrExpr] = useState("");

  const [report, setReport] = useState<ValidationReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const addSingleRule = () => {
    const v = srVar || variableList[0]?.name;
    if (!v) return;
    if (srDisallowMiss) {
      setSingleRules((p) => [
        ...p,
        { name: `${v}: No Missing`, variable: v, kind: { kind: "disallow_missing" } },
      ]);
      return;
    }
    const lo = srMin.trim() ? Number(srMin.trim()) : null;
    const hi = srMax.trim() ? Number(srMax.trim()) : null;
    if (lo === null && hi === null) {
      setError("Isi batas Min/Max atau centang Disallow Missing.");
      return;
    }
    setSingleRules((p) => [
      ...p,
      {
        name: `${v} [${lo ?? "-∞"}, ${hi ?? "+∞"}]`,
        variable: v,
        kind: { kind: "numeric_range", min: lo, max: hi },
      },
    ]);
    setSrMin("");
    setSrMax("");
  };

  const addCrossRule = () => {
    if (!crExpr.trim()) return;
    setCrossRules((p) => [
      ...p,
      { name: crName.trim() || `Rule ${p.length + 1}`, expression: crExpr.trim() },
    ]);
    setCrName("");
    setCrExpr("");
  };

  const handleOk = async () => {
    setError(null);
    setBusy(true);
    try {
      const resp = await tauriApi.dataValidate({
        id_variable: idVar || null,
        max_missing_pct_per_case: maxMissPct.trim() ? Number(maxMissPct) : null,
        check_constant_vars: checkConst,
        single_rules: singleRules,
        cross_rules: crossRules,
        add_violation_count_var: indicatorVar.trim() || null,
      });
      await applySnapshot(resp.snapshot);
      setReport(resp.report);
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Validate Data"
      open={activeDialog === "data_validation"}
      onClose={() => {
        setReport(null);
        closeDialog();
      }}
      onOk={handleOk}
      onReset={() => {
        setSingleRules([]);
        setCrossRules([]);
        setReport(null);
        setError(null);
      }}
      okLabel={report ? "Run Again" : "Validate"}
      busy={busy}
      error={error}
      maxWidthClass="max-w-[780px]"
    >
      <div className="space-y-3">
        {/* Basic Checks */}
        <div className="grid grid-cols-12 gap-2.5 rounded-sm border p-2.5" style={{ borderColor: "var(--snv-border)" }}>
          <label className="col-span-4 flex flex-col gap-1">
            <span className="text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
              Case ID Variable (cek unik/kosong):
            </span>
            <select
              value={idVar}
              onChange={(e) => setIdVar(e.target.value)}
              className="h-7 rounded-sm border px-1.5"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            >
              <option value="">(None)</option>
              {variableList.map((v) => (
                <option key={v.name} value={v.name}>
                  {v.name}
                </option>
              ))}
            </select>
          </label>
          <label className="col-span-3 flex flex-col gap-1">
            <span className="text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
              Max % Missing / Case:
            </span>
            <input
              type="number"
              min={0}
              max={100}
              value={maxMissPct}
              onChange={(e) => setMaxMissPct(e.target.value)}
              className="h-7 rounded-sm border px-2"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
          </label>
          <label className="col-span-3 flex flex-col gap-1">
            <span className="text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
              Save Violation Count Var:
            </span>
            <input
              type="text"
              value={indicatorVar}
              onChange={(e) => setIndicatorVar(e.target.value)}
              className="h-7 rounded-sm border px-2"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
          </label>
          <label className="col-span-2 flex items-end gap-1.5 pb-1 text-[12.5px]">
            <input
              type="checkbox"
              checked={checkConst}
              onChange={(e) => setCheckConst(e.target.checked)}
            />
            <span>Constant vars</span>
          </label>
        </div>

        {/* Single & Cross-Variable Rules */}
        <div className="grid grid-cols-2 gap-3">
          <div className="space-y-2 rounded-sm border p-2.5" style={{ borderColor: "var(--snv-border)" }}>
            <div className="text-[12.5px] font-semibold">Single-Variable Rules</div>
            <div className="grid grid-cols-12 gap-1.5">
              <select
                value={srVar || variableList[0]?.name || ""}
                onChange={(e) => setSrVar(e.target.value)}
                className="col-span-5 h-6 rounded-sm border px-1"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              >
                {variableList.map((v) => (
                  <option key={v.name} value={v.name}>
                    {v.name}
                  </option>
                ))}
              </select>
              <input
                type="text"
                disabled={srDisallowMiss}
                value={srMin}
                onChange={(e) => setSrMin(e.target.value)}
                placeholder="Min"
                className="col-span-3 h-6 rounded-sm border px-1.5 disabled:opacity-45"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
              <input
                type="text"
                disabled={srDisallowMiss}
                value={srMax}
                onChange={(e) => setSrMax(e.target.value)}
                placeholder="Max"
                className="col-span-4 h-6 rounded-sm border px-1.5 disabled:opacity-45"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
            </div>
            <div className="flex items-center justify-between">
              <label className="flex items-center gap-1.5 text-[12.5px]">
                <input
                  type="checkbox"
                  checked={srDisallowMiss}
                  onChange={(e) => setSrDisallowMiss(e.target.checked)}
                />
                <span>Disallow Missing</span>
              </label>
              <button
                type="button"
                onClick={addSingleRule}
                className="flex items-center gap-1 rounded-sm border px-2 py-0.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
                style={{ borderColor: "var(--snv-border)" }}
              >
                <Plus className="h-3 w-3" /> Add Rule
              </button>
            </div>
            <div className="max-h-20 overflow-y-auto space-y-0.5 text-[12.5px]">
              {singleRules.map((r, idx) => (
                <div key={idx} className="flex items-center justify-between rounded-sm px-1.5 py-0.5 bg-[var(--snv-surface-muted)]">
                  <span className="truncate">{r.name}</span>
                  <button type="button" onClick={() => setSingleRules((p) => p.filter((_, i) => i !== idx))} className="text-red-600 dark:text-red-400">
                    <Trash2 className="h-3 w-3" />
                  </button>
                </div>
              ))}
            </div>
          </div>

          <div className="space-y-2 rounded-sm border p-2.5" style={{ borderColor: "var(--snv-border)" }}>
            <div className="text-[12.5px] font-semibold">Cross-Variable Expression Rules (TRUE = Violation)</div>
            <input
              type="text"
              value={crName}
              onChange={(e) => setCrName(e.target.value)}
              placeholder="Nama aturan (mis. Usia < 17 & Menikah)"
              className="h-6 w-full rounded-sm border px-2 text-[13px]"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
            <div className="flex gap-1.5">
              <input
                type="text"
                value={crExpr}
                onChange={(e) => setCrExpr(e.target.value)}
                placeholder="Ekspresi: usia < 17 AND gender = 1"
                className="h-6 flex-1 rounded-sm border px-2 font-mono-code text-[12.5px]"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
              <button
                type="button"
                onClick={addCrossRule}
                className="flex items-center gap-1 rounded-sm border px-2 py-0.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
                style={{ borderColor: "var(--snv-border)" }}
              >
                <Plus className="h-3 w-3" /> Add
              </button>
            </div>
            <div className="max-h-20 overflow-y-auto space-y-0.5 text-[12.5px]">
              {crossRules.map((r, idx) => (
                <div key={idx} className="flex items-center justify-between rounded-sm px-1.5 py-0.5 bg-[var(--snv-surface-muted)]">
                  <span className="truncate font-mono-code">{r.name}: {r.expression}</span>
                  <button type="button" onClick={() => setCrossRules((p) => p.filter((_, i) => i !== idx))} className="text-red-600 dark:text-red-400">
                    <Trash2 className="h-3 w-3" />
                  </button>
                </div>
              ))}
            </div>
          </div>
        </div>

        {/* Inline Validation Report Table */}
        {report && (
          <div className="rounded-sm border p-2.5" style={{ borderColor: "var(--snv-border)", backgroundColor: "var(--snv-surface-muted)" }}>
            <div className="mb-1.5 flex items-center justify-between text-[13px] font-semibold">
              <span>
                Validation Summary: {report.total_violations} violation(s) in {report.cases_with_violations} of {report.total_cases} cases
              </span>
              {report.added_indicator_variable && (
                <span className="text-[12.5px] text-emerald-700 dark:text-emerald-400">
                  Saved to '{report.added_indicator_variable}'
                </span>
              )}
            </div>
            {report.violations.length === 0 ? (
              <div className="text-[13px] text-emerald-700 dark:text-emerald-400">
                Tidak ditemukan pelanggaran aturan validasi.
              </div>
            ) : (
              <div className="max-h-40 overflow-y-auto rounded-sm border" style={{ borderColor: "var(--snv-border)", backgroundColor: "var(--snv-surface)" }}>
                <table className="w-full border-collapse text-[12.5px]">
                  <thead style={{ backgroundColor: "var(--snv-header-bg)" }}>
                    <tr>
                      <th className="border-b px-2 py-1 text-left">Case</th>
                      <th className="border-b px-2 py-1 text-left">Rule</th>
                      <th className="border-b px-2 py-1 text-left">Variable</th>
                      <th className="border-b px-2 py-1 text-left">Detail</th>
                    </tr>
                  </thead>
                  <tbody>
                    {report.violations.slice(0, 100).map((v, idx) => (
                      <tr key={idx} className="border-b" style={{ borderColor: "var(--snv-border-subtle)" }}>
                        <td className="px-2 py-0.5 tabular-nums">{v.case_number || "-"}</td>
                        <td className="px-2 py-0.5 font-medium">{v.rule_name}</td>
                        <td className="px-2 py-0.5">{v.variable ?? "-"}</td>
                        <td className="px-2 py-0.5">{v.detail}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </div>
        )}
      </div>
    </SpssDialogShell>
  );
};
