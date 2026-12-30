import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const CrosstabsDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_crosstabs");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [rowVars, setRowVars] = useState<string[]>([]);
  const [colVars, setColVars] = useState<string[]>([]);
  const [layerVars, setLayerVars] = useState<string[]>([]);

  const [chiSquare, setChiSquare] = useState(true);
  const [symmetric, setSymmetric] = useState(false);
  const [directional, setDirectional] = useState(false);
  const [kappa, setKappa] = useState(false);
  const [risk, setRisk] = useState(false);

  const [showExpected, setShowExpected] = useState(false);
  const [showRowPct, setShowRowPct] = useState(true);
  const [showColPct, setShowColPct] = useState(false);
  const [showTotalPct, setShowTotalPct] = useState(false);
  const [showResiduals, setShowResiduals] = useState(false);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const buildParams = (): ProcedureParams =>
    buildProcParams({
      row_vars: rowVars,
      col_vars: colVars,
      layer_vars: layerVars.length > 0 ? layerVars : undefined,
      chi_square: chiSquare,
      symmetric_measures: symmetric,
      directional_measures: directional,
      kappa,
      risk,
      show_expected: showExpected,
      show_row_pct: showRowPct,
      show_col_pct: showColPct,
      show_total_pct: showTotalPct,
      show_residuals: showResiduals,
    });

  const handleReset = () => {
    setRowVars([]);
    setColVars([]);
    setLayerVars([]);
    setChiSquare(true);
    setSymmetric(false);
    setDirectional(false);
    setKappa(false);
    setRisk(false);
    setShowExpected(false);
    setShowRowPct(true);
    setShowColPct(false);
    setShowTotalPct(false);
    setShowResiduals(false);
    setError(null);
  };

  const canRun = rowVars.length > 0 && colVars.length > 0;

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("base.crosstabs", buildParams());
      pushToast("Crosstabs selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Crosstabs"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      maxWidthClass="max-w-[740px]"
      buildProcedurePaste={() =>
        canRun ? { procedureId: "base.crosstabs", params: buildParams() } : null
      }
      helpText="Tabel kontingensi 2D/3D (dengan Layer Tray) lengkap dengan Chi-Square, Yates, Fisher Exact 2x2, Phi/Cramer's V, Gamma, Kappa, dan Risk (OR/RR)."
    >
      <div className="flex flex-col gap-3">
        <VariableTransferList
          variables={variables}
          sourceHeightClass="h-56"
          buckets={[
            {
              id: "rows",
              label: "Row(s):",
              mode: "multiple",
              selected: rowVars,
              onChange: setRowVars,
              heightClass: "h-16",
            },
            {
              id: "cols",
              label: "Column(s):",
              mode: "multiple",
              selected: colVars,
              onChange: setColVars,
              heightClass: "h-16",
            },
            {
              id: "layers",
              label: "Layer 1 of 1 (Optional 3D Pivot Layer):",
              mode: "multiple",
              selected: layerVars,
              onChange: setLayerVars,
              heightClass: "h-14",
            },
          ]}
        />

        <div
          className="grid grid-cols-2 gap-3 rounded-sm border p-2.5"
          style={{ borderColor: "var(--snv-border)" }}
        >
          <div className="flex flex-col gap-1">
            <span className="text-[12.5px] font-semibold">Statistics</span>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={chiSquare}
                onChange={(e) => setChiSquare(e.target.checked)}
              />
              <span>Chi-square (Pearson, Yates, LR, Fisher Exact)</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={symmetric}
                onChange={(e) => setSymmetric(e.target.checked)}
              />
              <span>Phi, Cramer&apos;s V, Contingency Coeff, Gamma, Tau-b/c</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={directional}
                onChange={(e) => setDirectional(e.target.checked)}
              />
              <span>Directional Measures (Somers&apos; d, Eta)</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={kappa}
                onChange={(e) => setKappa(e.target.checked)}
              />
              <span>Cohen&apos;s Kappa</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={risk}
                onChange={(e) => setRisk(e.target.checked)}
              />
              <span>Risk (Odds Ratio & Relative Risk 2x2)</span>
            </label>
          </div>

          <div className="flex flex-col gap-1">
            <span className="text-[12.5px] font-semibold">Cells Display</span>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={showExpected}
                onChange={(e) => setShowExpected(e.target.checked)}
              />
              <span>Expected Counts</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={showRowPct}
                onChange={(e) => setShowRowPct(e.target.checked)}
              />
              <span>Row Percentages</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={showColPct}
                onChange={(e) => setShowColPct(e.target.checked)}
              />
              <span>Column Percentages</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={showTotalPct}
                onChange={(e) => setShowTotalPct(e.target.checked)}
              />
              <span>Total Percentages</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={showResiduals}
                onChange={(e) => setShowResiduals(e.target.checked)}
              />
              <span>Residuals (Unstd, Std, Adjusted)</span>
            </label>
          </div>
        </div>
      </div>
    </SpssDialogShell>
  );
};
