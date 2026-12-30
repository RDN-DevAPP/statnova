import React, { useEffect, useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { BinningMethod, UpperEndpointMode } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";

export const BinningDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const openDialog = useAppStore((s) => s.openDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const isOptimal = activeDialog === "optimal_binning";
  const open = activeDialog === "visual_binning" || isOptimal;
  const numericVars = variableList.filter((v) => v.var_type.kind !== "string");

  const [sourceVar, setSourceVar] = useState("");
  const [targetVar, setTargetVar] = useState("");
  const [methodKind, setMethodKind] = useState<
    "equal_width" | "equal_percentiles" | "mean_and_std_dev" | "custom_cutpoints"
  >("equal_width");
  const [numBins, setNumBins] = useState(4);
  const [cutpointsText, setCutpointsText] = useState("25, 50, 75");
  const [sdText, setSdText] = useState("-1, 0, 1");
  const [upperMode, setUpperMode] = useState<UpperEndpointMode>("upper_included");
  const [reverseOrder, setReverseOrder] = useState(false);

  // Optimal binning fields
  const [guideVar, setGuideVar] = useState("");
  const [minBinSize, setMinBinSize] = useState(5);
  const [maxBins, setMaxBins] = useState(5);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    if (!sourceVar && numericVars[0]) {
      setSourceVar(numericVars[0].name);
      setTargetVar(`${numericVars[0].name}_binned`);
    }
    if (!guideVar && variableList[0]) {
      setGuideVar(variableList[0].name);
    }
  }, [open, numericVars, variableList, sourceVar, guideVar]);

  const handleOk = async () => {
    setError(null);
    if (!sourceVar || !targetVar.trim()) {
      setError("Pilih variabel sumber dan masukkan nama variabel output.");
      return;
    }
    setBusy(true);
    try {
      if (isOptimal) {
        if (!guideVar) {
          setError("Pilih Guide (Target) Variable untuk Optimal Binning.");
          setBusy(false);
          return;
        }
        const resp = await tauriApi.transformOptimalBinning({
          source_variable: sourceVar,
          guide_variable: guideVar,
          target_variable: targetVar.trim(),
          target_label: null,
          min_bin_size: Math.max(1, minBinSize),
          max_bins: Math.max(2, maxBins),
        });
        await applySnapshot(resp.snapshot);
      } else {
        let method: BinningMethod;
        if (methodKind === "equal_width") {
          method = { kind: "equal_width", num_bins: Math.max(2, numBins) };
        } else if (methodKind === "equal_percentiles") {
          method = { kind: "equal_percentiles", num_bins: Math.max(2, numBins) };
        } else if (methodKind === "mean_and_std_dev") {
          const vals = sdText
            .split(",")
            .map((s) => Number(s.trim()))
            .filter(Number.isFinite);
          method = { kind: "mean_and_std_dev", sd_multiples: vals };
        } else {
          const vals = cutpointsText
            .split(",")
            .map((s) => Number(s.trim()))
            .filter(Number.isFinite);
          method = { kind: "custom_cutpoints", cutpoints: vals };
        }
        const resp = await tauriApi.transformVisualBinning({
          source_variable: sourceVar,
          target_variable: targetVar.trim(),
          target_label: null,
          method,
          upper_endpoint: upperMode,
          reverse_order: reverseOrder,
        });
        await applySnapshot(resp.snapshot);
      }
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title={isOptimal ? "Optimal Binning (MDLP)" : "Visual Binning"}
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      busy={busy}
      error={error}
      maxWidthClass="max-w-[540px]"
    >
      <div className="space-y-3">
        <div className="flex border-b" style={{ borderColor: "var(--snv-border)" }}>
          <button
            type="button"
            onClick={() => openDialog("visual_binning")}
            className="border-b-2 px-3 py-1 font-medium"
            style={{
              borderColor: !isOptimal ? "var(--snv-accent)" : "transparent",
              color: !isOptimal ? "var(--snv-accent)" : "var(--snv-text-muted)",
            }}
          >
            Visual Binning
          </button>
          <button
            type="button"
            onClick={() => openDialog("optimal_binning")}
            className="border-b-2 px-3 py-1 font-medium"
            style={{
              borderColor: isOptimal ? "var(--snv-accent)" : "transparent",
              color: isOptimal ? "var(--snv-accent)" : "var(--snv-text-muted)",
            }}
          >
            Optimal Binning (MDLP)
          </button>
        </div>

        <div className="grid grid-cols-2 gap-3">
          <label className="flex flex-col gap-1">
            <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
              Input Numeric Variable:
            </span>
            <select
              value={sourceVar}
              onChange={(e) => {
                setSourceVar(e.target.value);
                setTargetVar(`${e.target.value}_bin`);
              }}
              className="h-7 rounded-sm border px-2"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            >
              {numericVars.map((v) => (
                <option key={v.name} value={v.name}>
                  {v.name}
                </option>
              ))}
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
              Binned Variable Name:
            </span>
            <input
              type="text"
              value={targetVar}
              onChange={(e) => setTargetVar(e.target.value)}
              className="h-7 rounded-sm border px-2"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
          </label>
        </div>

        {isOptimal ? (
          <div className="space-y-2.5">
            <label className="flex flex-col gap-1">
              <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
                Optimize with Respect to (Categorical Guide Variable):
              </span>
              <select
                value={guideVar}
                onChange={(e) => setGuideVar(e.target.value)}
                className="h-7 rounded-sm border px-2"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              >
                {variableList.map((v) => (
                  <option key={v.name} value={v.name}>
                    {v.name}
                  </option>
                ))}
              </select>
            </label>
            <div className="grid grid-cols-2 gap-3">
              <label className="flex flex-col gap-1">
                <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
                  Min Cases per Bin:
                </span>
                <input
                  type="number"
                  min={1}
                  value={minBinSize}
                  onChange={(e) => setMinBinSize(Number(e.target.value))}
                  className="h-7 rounded-sm border px-2"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
                  Maximum Bins:
                </span>
                <input
                  type="number"
                  min={2}
                  max={50}
                  value={maxBins}
                  onChange={(e) => setMaxBins(Number(e.target.value))}
                  className="h-7 rounded-sm border px-2"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </label>
            </div>
          </div>
        ) : (
          <div className="space-y-2.5">
            <label className="flex flex-col gap-1">
              <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
                Cutpoint Strategy:
              </span>
              <select
                value={methodKind}
                onChange={(e) =>
                  setMethodKind(
                    e.target.value as
                      | "equal_width"
                      | "equal_percentiles"
                      | "mean_and_std_dev"
                      | "custom_cutpoints",
                  )
                }
                className="h-7 rounded-sm border px-2"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              >
                <option value="equal_width">Equal Width Intervals</option>
                <option value="equal_percentiles">Equal Percentiles Based on Scanned Cases</option>
                <option value="mean_and_std_dev">Cutpoints at Mean and Selected SDs</option>
                <option value="custom_cutpoints">Custom Cutpoints</option>
              </select>
            </label>

            {(methodKind === "equal_width" || methodKind === "equal_percentiles") && (
              <label className="flex flex-col gap-1">
                <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
                  Number of Bins:
                </span>
                <input
                  type="number"
                  min={2}
                  max={50}
                  value={numBins}
                  onChange={(e) => setNumBins(Number(e.target.value))}
                  className="h-7 w-32 rounded-sm border px-2"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </label>
            )}

            {methodKind === "mean_and_std_dev" && (
              <label className="flex flex-col gap-1">
                <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
                  SD Multiples (pisahkan koma):
                </span>
                <input
                  type="text"
                  value={sdText}
                  onChange={(e) => setSdText(e.target.value)}
                  className="h-7 rounded-sm border px-2"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </label>
            )}

            {methodKind === "custom_cutpoints" && (
              <label className="flex flex-col gap-1">
                <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
                  Cutpoints (pisahkan koma):
                </span>
                <input
                  type="text"
                  value={cutpointsText}
                  onChange={(e) => setCutpointsText(e.target.value)}
                  className="h-7 rounded-sm border px-2"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </label>
            )}

            <div className="flex flex-wrap items-center gap-4 pt-1">
              <label className="flex items-center gap-1.5">
                <input
                  type="radio"
                  checked={upperMode === "upper_included"}
                  onChange={() => setUpperMode("upper_included")}
                />
                <span>Upper endpoints: Included (&lt;=)</span>
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="radio"
                  checked={upperMode === "upper_excluded"}
                  onChange={() => setUpperMode("upper_excluded")}
                />
                <span>Excluded (&lt;)</span>
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={reverseOrder}
                  onChange={(e) => setReverseOrder(e.target.checked)}
                />
                <span>Reverse order</span>
              </label>
            </div>
          </div>
        )}
      </div>
    </SpssDialogShell>
  );
};
