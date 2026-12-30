import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const ReliabilityDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const isRel = activeDialog === "analyze_reliability";
  const isMds = activeDialog === "analyze_mds";
  const open = isRel || isMds;

  const [items, setItems] = useState<string[]>([]);
  const [model, setModel] = useState<
    "alpha" | "split_half" | "guttman" | "parallel" | "strict_parallel"
  >("alpha");
  const [itemTotal, setItemTotal] = useState(true);
  const [interCorr, setInterCorr] = useState(false);
  const [interCov, setInterCov] = useState(false);
  const [icc, setIcc] = useState(false);
  const [iccModel, setIccModel] = useState<"two_way_mixed" | "two_way_random" | "one_way_random">(
    "two_way_mixed",
  );
  const [iccType, setIccType] = useState<"consistency" | "absolute">("consistency");

  // MDS options
  const [mdsDims, setMdsDims] = useState("2");
  const [mdsMetric, setMdsMetric] = useState("euclidean");

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const buildReq = (): { procedureId: string; params: ProcedureParams } | null => {
    if (isRel) {
      if (items.length < 2) return null;
      return {
        procedureId: "base.reliability",
        params: buildProcParams({
          items,
          model,
          item_total: itemTotal,
          inter_item_corr: interCorr,
          inter_item_cov: interCov,
          icc,
          icc_model: iccModel,
          icc_type: iccType,
        }),
      };
    }
    if (items.length < 3) return null;
    return {
      procedureId: "base.mds",
      params: buildProcParams(
        {
          variables: items,
          dimensions: parseInt(mdsDims, 10) || 2,
          metric: mdsMetric,
        },
        new Set(["dimensions"]),
      ),
    };
  };

  const handleReset = () => {
    setItems([]);
    setModel("alpha");
    setItemTotal(true);
    setInterCorr(false);
    setInterCov(false);
    setIcc(false);
    setIccModel("two_way_mixed");
    setIccType("consistency");
    setMdsDims("2");
    setMdsMetric("euclidean");
    setError(null);
  };

  const handleOk = async () => {
    const req = buildReq();
    if (!req) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(req.procedureId, req.params);
      pushToast(isRel ? "Reliability Analysis selesai" : "Multidimensional Scaling selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title={isRel ? "Reliability Analysis" : "Multidimensional Scaling (PROXSCAL / SMACOF)"}
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={buildReq() === null}
      busy={busy}
      error={error}
      buildProcedurePaste={buildReq}
      helpText={
        isRel
          ? "Cronbach's Alpha, Split-Half, Guttman L1-L6, Parallel, Item-Total Statistics (Alpha if Item Deleted), dan Intraclass Correlation (ICC)."
          : "Classical Torgerson + SMACOF Multidimensional Scaling dengan Kruskal Stress-I dan RSQ."
      }
    >
      <div className="flex flex-col gap-3">
        <VariableTransferList
          variables={variables}
          sourceFilter="numeric"
          buckets={[
            {
              id: "items",
              label: isRel ? "Items (min 2):" : "Variables (min 3):",
              mode: "multiple",
              filter: "numeric",
              selected: items,
              onChange: setItems,
              heightClass: "h-40",
            },
          ]}
        />

        {isRel ? (
          <div
            className="grid grid-cols-2 gap-3 rounded-sm border p-2.5"
            style={{ borderColor: "var(--snv-border)" }}
          >
            <div className="flex flex-col gap-1.5">
              <label className="flex items-center gap-2">
                <span className="text-[12.5px] font-semibold">Model:</span>
                <select
                  value={model}
                  onChange={(e) => setModel(e.target.value as typeof model)}
                  className="h-6 flex-1 rounded-sm border px-1.5 text-[13px]"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                >
                  <option value="alpha">Alpha (Cronbach)</option>
                  <option value="split_half">Split-half</option>
                  <option value="guttman">Guttman (L1–L6)</option>
                  <option value="parallel">Parallel</option>
                  <option value="strict_parallel">Strict parallel</option>
                </select>
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={itemTotal}
                  onChange={(e) => setItemTotal(e.target.checked)}
                />
                <span>Scale if item deleted (Item-Total Statistics)</span>
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={interCorr}
                  onChange={(e) => setInterCorr(e.target.checked)}
                />
                <span>Inter-Item Correlations</span>
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={interCov}
                  onChange={(e) => setInterCov(e.target.checked)}
                />
                <span>Inter-Item Covariances</span>
              </label>
            </div>

            <div className="flex flex-col gap-1.5">
              <label className="flex items-center gap-1.5 font-semibold">
                <input
                  type="checkbox"
                  checked={icc}
                  onChange={(e) => setIcc(e.target.checked)}
                />
                <span>Intraclass Correlation Coefficient (ICC)</span>
              </label>
              <label className="flex items-center gap-2 text-[12.5px]">
                <span>Model:</span>
                <select
                  disabled={!icc}
                  value={iccModel}
                  onChange={(e) => setIccModel(e.target.value as typeof iccModel)}
                  className="h-6 flex-1 rounded-sm border px-1.5 disabled:opacity-45"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                >
                  <option value="two_way_mixed">Two-Way Mixed</option>
                  <option value="two_way_random">Two-Way Random</option>
                  <option value="one_way_random">One-Way Random</option>
                </select>
              </label>
              <label className="flex items-center gap-2 text-[12.5px]">
                <span>Type:</span>
                <select
                  disabled={!icc || iccModel === "one_way_random"}
                  value={iccType}
                  onChange={(e) => setIccType(e.target.value as typeof iccType)}
                  className="h-6 flex-1 rounded-sm border px-1.5 disabled:opacity-45"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                >
                  <option value="consistency">Consistency</option>
                  <option value="absolute">Absolute Agreement</option>
                </select>
              </label>
            </div>
          </div>
        ) : (
          <div
            className="grid grid-cols-2 gap-3 rounded-sm border p-2.5"
            style={{ borderColor: "var(--snv-border)" }}
          >
            <label className="flex items-center gap-2 text-[13px]">
              <span className="font-semibold">Dimensions (1–3):</span>
              <input
                type="number"
                min={1}
                max={3}
                value={mdsDims}
                onChange={(e) => setMdsDims(e.target.value)}
                className="h-6 w-16 rounded-sm border px-1.5"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                }}
              />
            </label>
            <label className="flex items-center gap-2 text-[13px]">
              <span className="font-semibold">Proximity Metric:</span>
              <select
                value={mdsMetric}
                onChange={(e) => setMdsMetric(e.target.value)}
                className="h-6 flex-1 rounded-sm border px-1.5"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                }}
              >
                <option value="euclidean">Euclidean</option>
                <option value="manhattan">Manhattan</option>
                <option value="chebychev">Chebychev</option>
              </select>
            </label>
          </div>
        )}
      </div>
    </SpssDialogShell>
  );
};
