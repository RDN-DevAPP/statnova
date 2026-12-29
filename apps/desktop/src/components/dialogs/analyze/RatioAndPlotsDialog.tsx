import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const RatioAndPlotsDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const isRatio = activeDialog === "analyze_ratio";
  const isPP = activeDialog === "analyze_pp";
  const isQQ = activeDialog === "analyze_qq";
  const open = isRatio || isPP || isQQ;

  // Ratio state
  const [numerator, setNumerator] = useState<string[]>([]);
  const [denominator, setDenominator] = useState<string[]>([]);
  const [groupVar, setGroupVar] = useState<string[]>([]);

  // QQ/PP state
  const [plotVars, setPlotVars] = useState<string[]>([]);
  const [distribution, setDistribution] = useState<"normal" | "uniform" | "exponential">("normal");

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const buildReq = (): { procedureId: string; params: ProcedureParams } | null => {
    if (isRatio) {
      if (numerator.length === 0 || denominator.length === 0) return null;
      return {
        procedureId: "base.ratio",
        params: buildProcParams({
          numerator: numerator[0],
          denominator: denominator[0],
          group_var: groupVar[0] ?? undefined,
        }),
      };
    }
    if (plotVars.length === 0) return null;
    return {
      procedureId: "base.qq_pp",
      params: buildProcParams({
        variables: plotVars,
        plot_kind: isPP ? "pp" : "qq",
        distribution,
      }),
    };
  };

  const handleReset = () => {
    setNumerator([]);
    setDenominator([]);
    setGroupVar([]);
    setPlotVars([]);
    setDistribution("normal");
    setError(null);
  };

  const handleOk = async () => {
    const req = buildReq();
    if (!req) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(req.procedureId, req.params);
      pushToast(
        isRatio ? "Ratio Statistics selesai" : `${isPP ? "P-P" : "Q-Q"} Plots selesai`,
        "info",
      );
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const title = isRatio ? "Ratio Statistics" : isPP ? "P-P Plots" : "Q-Q Plots";
  const canRun = buildReq() !== null;

  return (
    <SpssDialogShell
      title={title}
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={buildReq}
      helpText={
        isRatio
          ? "Menghitung rasio Numerator / Denominator (Mean, Median, Weighted Mean, PRD, COD)."
          : "Menghitung koordinat Q-Q / P-P plot dengan rumus Blom terhadap distribusi Normal, Uniform, atau Eksponensial."
      }
    >
      {isRatio ? (
        <VariableTransferList
          variables={variables}
          buckets={[
            {
              id: "num",
              label: "Numerator (Numeric):",
              mode: "single",
              filter: "numeric",
              selected: numerator,
              onChange: setNumerator,
            },
            {
              id: "den",
              label: "Denominator (Numeric):",
              mode: "single",
              filter: "numeric",
              selected: denominator,
              onChange: setDenominator,
            },
            {
              id: "grp",
              label: "Group Variable (Optional):",
              mode: "single",
              filter: "all",
              selected: groupVar,
              onChange: setGroupVar,
            },
          ]}
        />
      ) : (
        <div className="flex flex-col gap-3">
          <VariableTransferList
            variables={variables}
            sourceFilter="numeric"
            buckets={[
              {
                id: "vars",
                label: "Variables:",
                mode: "multiple",
                filter: "numeric",
                selected: plotVars,
                onChange: setPlotVars,
                heightClass: "h-40",
              },
            ]}
          />
          <div
            className="flex items-center gap-3 rounded-sm border p-2.5"
            style={{ borderColor: "var(--snv-border)" }}
          >
            <span className="text-[11.5px] font-semibold">Test Distribution:</span>
            <select
              value={distribution}
              onChange={(e) => setDistribution(e.target.value as typeof distribution)}
              className="h-6 rounded-sm border px-2 text-[11.5px]"
              style={{
                backgroundColor: "var(--snv-surface)",
                borderColor: "var(--snv-border)",
              }}
            >
              <option value="normal">Normal</option>
              <option value="uniform">Uniform</option>
              <option value="exponential">Exponential</option>
            </select>
          </div>
        </div>
      )}
    </SpssDialogShell>
  );
};
