import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const QualityControlDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const isControl = activeDialog === "analyze_control_chart";
  const isPareto = activeDialog === "analyze_pareto";
  const open = isControl || isPareto;

  // Control chart state
  const [measureVar, setMeasureVar] = useState<string[]>([]);
  const [subgroupVar, setSubgroupVar] = useState<string[]>([]);
  const [sampleSizeVar, setSampleSizeVar] = useState<string[]>([]);
  const [chartType, setChartType] = useState<
    "xbar_r" | "xbar_s" | "imr" | "p" | "np" | "c" | "u"
  >("xbar_r");
  const [subgroupSize, setSubgroupSize] = useState("5");
  const [sampleSize, setSampleSize] = useState("100");
  const [lsl, setLsl] = useState("");
  const [usl, setUsl] = useState("");

  // Pareto state
  const [categoryVar, setCategoryVar] = useState<string[]>([]);
  const [countVar, setCountVar] = useState<string[]>([]);
  const [otherThreshold, setOtherThreshold] = useState("0");

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const buildReq = (): { procedureId: string; params: ProcedureParams } | null => {
    if (isControl) {
      if (measureVar.length === 0) return null;
      return {
        procedureId: "base.control_chart",
        params: buildProcParams(
          {
            variable: measureVar[0],
            chart_type: chartType,
            subgroup_var: subgroupVar[0] ?? undefined,
            subgroup_size: parseInt(subgroupSize, 10) || 5,
            sample_size_var: sampleSizeVar[0] ?? undefined,
            sample_size: parseFloat(sampleSize) || 100,
            lsl: lsl.trim() ? parseFloat(lsl) : undefined,
            usl: usl.trim() ? parseFloat(usl) : undefined,
          },
          new Set(["subgroup_size"]),
        ),
      };
    }
    if (categoryVar.length === 0) return null;
    return {
      procedureId: "base.pareto",
      params: buildProcParams({
        category_var: categoryVar[0],
        count_var: countVar[0] ?? undefined,
        other_threshold_pct: parseFloat(otherThreshold) || 0,
      }),
    };
  };

  const handleReset = () => {
    setMeasureVar([]);
    setSubgroupVar([]);
    setSampleSizeVar([]);
    setChartType("xbar_r");
    setSubgroupSize("5");
    setSampleSize("100");
    setLsl("");
    setUsl("");
    setCategoryVar([]);
    setCountVar([]);
    setOtherThreshold("0");
    setError(null);
  };

  const handleOk = async () => {
    const req = buildReq();
    if (!req) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(req.procedureId, req.params);
      pushToast(isControl ? "Control Chart SPC selesai" : "Pareto Chart selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title={isControl ? "Control Charts (SPC)" : "Pareto Charts"}
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={buildReq() === null}
      busy={busy}
      error={error}
      buildProcedurePaste={buildReq}
      helpText={
        isControl
          ? "Statistical Process Control (X-Bar/R, X-Bar/S, I-MR, p, np, c, u) lengkap dengan Cp/Cpk dan deteksi Western Electric Rules 1–4."
          : "Analisis Pareto mengurutkan kategori cacat/penyebab dari tertinggi beserta persentase kumulatif."
      }
    >
      {isControl ? (
        <div className="flex flex-col gap-3">
          <VariableTransferList
            variables={variables}
            sourceHeightClass="h-44"
            buckets={[
              {
                id: "var",
                label: "Process Measurement / Defect Count (Numeric):",
                mode: "single",
                filter: "numeric",
                selected: measureVar,
                onChange: setMeasureVar,
              },
              {
                id: "sg",
                label: "Subgroups Defined by (Optional):",
                mode: "single",
                filter: "all",
                selected: subgroupVar,
                onChange: setSubgroupVar,
              },
              {
                id: "sz",
                label: "Sample Size Variable (for p / np / u, Optional):",
                mode: "single",
                filter: "numeric",
                selected: sampleSizeVar,
                onChange: setSampleSizeVar,
              },
            ]}
          />

          <div
            className="grid grid-cols-2 gap-3 rounded-sm border p-2.5"
            style={{ borderColor: "var(--snv-border)" }}
          >
            <div className="flex flex-col gap-1.5">
              <label className="flex flex-col gap-0.5 text-[12.5px]">
                <span className="font-semibold">Chart Type:</span>
                <select
                  value={chartType}
                  onChange={(e) => setChartType(e.target.value as typeof chartType)}
                  className="h-6 rounded-sm border px-1.5"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                >
                  <option value="xbar_r">X-Bar, R (Subgroup Means & Ranges)</option>
                  <option value="xbar_s">X-Bar, S (Subgroup Means & Std Dev)</option>
                  <option value="imr">Individuals, Moving Range (I-MR)</option>
                  <option value="p">p Chart (Proportion Nonconforming)</option>
                  <option value="np">np Chart (Number Nonconforming)</option>
                  <option value="c">c Chart (Number of Nonconformities)</option>
                  <option value="u">u Chart (Nonconformities per Unit)</option>
                </select>
              </label>

              {(chartType === "xbar_r" || chartType === "xbar_s") && subgroupVar.length === 0 && (
                <label className="flex items-center gap-2 text-[12.5px]">
                  <span>Fixed Subgroup Size (2–25):</span>
                  <input
                    type="number"
                    min={2}
                    max={25}
                    value={subgroupSize}
                    onChange={(e) => setSubgroupSize(e.target.value)}
                    className="h-6 w-16 rounded-sm border px-1.5"
                    style={{
                      backgroundColor: "var(--snv-surface)",
                      borderColor: "var(--snv-border)",
                    }}
                  />
                </label>
              )}

              {(chartType === "p" || chartType === "np" || chartType === "u") &&
                sampleSizeVar.length === 0 && (
                  <label className="flex items-center gap-2 text-[12.5px]">
                    <span>Constant Sample Size:</span>
                    <input
                      type="number"
                      min={1}
                      value={sampleSize}
                      onChange={(e) => setSampleSize(e.target.value)}
                      className="h-6 w-20 rounded-sm border px-1.5"
                      style={{
                        backgroundColor: "var(--snv-surface)",
                        borderColor: "var(--snv-border)",
                      }}
                    />
                  </label>
                )}
            </div>

            <div className="flex flex-col gap-1.5">
              <span className="text-[12.5px] font-semibold">
                Specification Limits (Optional Cp / Cpk)
              </span>
              <div className="grid grid-cols-2 gap-2">
                <label className="flex flex-col gap-0.5 text-[12.5px]">
                  <span>LSL:</span>
                  <input
                    type="number"
                    step="any"
                    value={lsl}
                    onChange={(e) => setLsl(e.target.value)}
                    placeholder="Lower Spec"
                    className="h-6 rounded-sm border px-1.5"
                    style={{
                      backgroundColor: "var(--snv-surface)",
                      borderColor: "var(--snv-border)",
                    }}
                  />
                </label>
                <label className="flex flex-col gap-0.5 text-[12.5px]">
                  <span>USL:</span>
                  <input
                    type="number"
                    step="any"
                    value={usl}
                    onChange={(e) => setUsl(e.target.value)}
                    placeholder="Upper Spec"
                    className="h-6 rounded-sm border px-1.5"
                    style={{
                      backgroundColor: "var(--snv-surface)",
                      borderColor: "var(--snv-border)",
                    }}
                  />
                </label>
              </div>
            </div>
          </div>
        </div>
      ) : (
        <div className="flex flex-col gap-3">
          <VariableTransferList
            variables={variables}
            buckets={[
              {
                id: "cat",
                label: "Category Axis (Defect / Cause Variable):",
                mode: "single",
                filter: "all",
                selected: categoryVar,
                onChange: setCategoryVar,
              },
              {
                id: "cnt",
                label: "Counts / Weights Variable (Optional):",
                mode: "single",
                filter: "numeric",
                selected: countVar,
                onChange: setCountVar,
              },
            ]}
          />
          <label
            className="flex items-center gap-2 rounded-sm border p-2.5 text-[13px]"
            style={{ borderColor: "var(--snv-border)" }}
          >
            <span>Group categories below (%) into &quot;Other&quot; (0 = off):</span>
            <input
              type="number"
              min={0}
              max={50}
              step={1}
              value={otherThreshold}
              onChange={(e) => setOtherThreshold(e.target.value)}
              className="h-6 w-16 rounded-sm border px-1.5"
              style={{
                backgroundColor: "var(--snv-surface)",
                borderColor: "var(--snv-border)",
              }}
            />
          </label>
        </div>
      )}
    </SpssDialogShell>
  );
};
