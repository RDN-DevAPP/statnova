import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type {
  AdpReport,
  ImputeNumericMethod,
  OutlierAction,
  RescaleMethod,
} from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";

export const AutoDataPrepDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const [selectedVars, setSelectedVars] = useState<string[]>([]);
  const [maxMissingPct, setMaxMissingPct] = useState(50);
  const [dropConst, setDropConst] = useState(true);
  const [outlierCutoff, setOutlierCutoff] = useState(3.0);
  const [outlierAction, setOutlierAction] = useState<OutlierAction>("trim_to_cutoff");
  const [imputeNum, setImputeNum] = useState<ImputeNumericMethod>("median");
  const [imputeMode, setImputeMode] = useState(true);
  const [rescaleKind, setRescaleKind] = useState<"z_score" | "min_max" | "none">("z_score");
  const [createNewDs, setCreateNewDs] = useState(false);

  const [report, setReport] = useState<AdpReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleOk = async () => {
    setError(null);
    const rescale: RescaleMethod =
      rescaleKind === "min_max"
        ? { kind: "min_max", min: 0.0, max: 1.0 }
        : { kind: rescaleKind };

    setBusy(true);
    try {
      const resp = await tauriApi.dataAutomatedPrep({
        variables: selectedVars,
        max_missing_pct: maxMissingPct,
        drop_constant_vars: dropConst,
        outlier_z_cutoff: outlierCutoff,
        outlier_action: outlierAction,
        impute_numeric: imputeNum,
        impute_nominal_mode: imputeMode,
        rescale,
        create_new_dataset: createNewDs,
        new_dataset_name: null,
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
      title="Automated Data Preparation (Prepare Data for Modeling)"
      open={activeDialog === "auto_data_prep"}
      onClose={() => {
        setReport(null);
        closeDialog();
      }}
      onOk={handleOk}
      onReset={() => {
        setSelectedVars([]);
        setReport(null);
        setError(null);
      }}
      okLabel={report ? "Run Again" : "Run ADP"}
      busy={busy}
      error={error}
      maxWidthClass="max-w-[780px]"
    >
      <div className="space-y-3">
        <VariableTransferList
          variables={variableList}
          sourceHeightClass="h-36"
          buckets={[
            {
              id: "adp_vars",
              label: "Fields to Prepare (kosong = seluruh variabel):",
              mode: "multiple",
              selected: selectedVars,
              onChange: setSelectedVars,
              heightClass: "h-28",
            },
          ]}
        />

        <div className="grid grid-cols-3 gap-2.5 rounded-sm border p-2.5" style={{ borderColor: "var(--snv-border)" }}>
          <label className="flex flex-col gap-1">
            <span className="text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
              Exclude if Missing &gt; (%):
            </span>
            <input
              type="number"
              min={0}
              max={100}
              value={maxMissingPct}
              onChange={(e) => setMaxMissingPct(Number(e.target.value))}
              className="h-7 rounded-sm border px-2"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
          </label>
          <label className="flex flex-col gap-1">
            <span className="text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
              Outlier |Z| Cutoff & Action:
            </span>
            <div className="flex gap-1">
              <input
                type="number"
                step={0.5}
                value={outlierCutoff}
                onChange={(e) => setOutlierCutoff(Number(e.target.value))}
                className="h-7 w-16 rounded-sm border px-1.5"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
              <select
                value={outlierAction}
                onChange={(e) => setOutlierAction(e.target.value as OutlierAction)}
                className="h-7 flex-1 rounded-sm border px-1"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              >
                <option value="trim_to_cutoff">Trim (Winsorize)</option>
                <option value="set_missing">Set Missing</option>
                <option value="none">None</option>
              </select>
            </div>
          </label>
          <label className="flex flex-col gap-1">
            <span className="text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
              Numeric Imputation:
            </span>
            <select
              value={imputeNum}
              onChange={(e) => setImputeNum(e.target.value as ImputeNumericMethod)}
              className="h-7 rounded-sm border px-1.5"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            >
              <option value="median">Median</option>
              <option value="mean">Mean</option>
              <option value="none">Do Not Impute</option>
            </select>
          </label>

          <label className="flex flex-col gap-1">
            <span className="text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
              Rescale Continuous Fields:
            </span>
            <select
              value={rescaleKind}
              onChange={(e) => setRescaleKind(e.target.value as "z_score" | "min_max" | "none")}
              className="h-7 rounded-sm border px-1.5"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            >
              <option value="z_score">Z-Score (Mean 0, SD 1)</option>
              <option value="min_max">Min-Max [0, 1]</option>
              <option value="none">None</option>
            </select>
          </label>

          <div className="col-span-2 flex flex-wrap items-end gap-4 pb-1 text-[13px]">
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={dropConst} onChange={(e) => setDropConst(e.target.checked)} />
              <span>Exclude constant fields</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={imputeMode} onChange={(e) => setImputeMode(e.target.checked)} />
              <span>Impute nominal with Mode</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={createNewDs} onChange={(e) => setCreateNewDs(e.target.checked)} />
              <span>Create new prepared dataset</span>
            </label>
          </div>
        </div>

        {/* Inline ADP Action Report Table */}
        {report && (
          <div className="rounded-sm border p-2.5" style={{ borderColor: "var(--snv-border)", backgroundColor: "var(--snv-surface-muted)" }}>
            <div className="mb-1.5 text-[13px] font-semibold">{report.summary}</div>
            <div className="max-h-40 overflow-y-auto rounded-sm border" style={{ borderColor: "var(--snv-border)", backgroundColor: "var(--snv-surface)" }}>
              <table className="w-full border-collapse text-[12.5px]">
                <thead style={{ backgroundColor: "var(--snv-header-bg)" }}>
                  <tr>
                    <th className="border-b px-2 py-1 text-left">Variable</th>
                    <th className="border-b px-2 py-1 text-left">Output</th>
                    <th className="border-b px-2 py-1 text-left">Action</th>
                    <th className="border-b px-2 py-1 text-right">Missing %</th>
                    <th className="border-b px-2 py-1 text-right">Outliers</th>
                    <th className="border-b px-2 py-1 text-right">Imputed</th>
                    <th className="border-b px-2 py-1 text-left">Rescale</th>
                  </tr>
                </thead>
                <tbody>
                  {report.actions.map((a) => (
                    <tr key={a.variable} className="border-b" style={{ borderColor: "var(--snv-border-subtle)" }}>
                      <td className="px-2 py-0.5 font-medium">{a.variable}</td>
                      <td className="px-2 py-0.5">{a.output_variable ?? "-"}</td>
                      <td className="px-2 py-0.5">{a.role_action}</td>
                      <td className="px-2 py-0.5 text-right tabular-nums">{a.missing_pct.toFixed(1)}%</td>
                      <td className="px-2 py-0.5 text-right tabular-nums">{a.outliers_handled}</td>
                      <td className="px-2 py-0.5 text-right tabular-nums">{a.imputed_count}</td>
                      <td className="px-2 py-0.5">{a.rescaled}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        )}
      </div>
    </SpssDialogShell>
  );
};
