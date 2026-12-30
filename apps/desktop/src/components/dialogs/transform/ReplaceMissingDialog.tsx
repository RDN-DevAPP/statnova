import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ReplaceMissingMethod } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";

type MethodKind =
  | "series_mean"
  | "mean_of_nearby_points"
  | "median_of_nearby_points"
  | "linear_interpolation"
  | "linear_trend_at_point";

export const ReplaceMissingDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const [selected, setSelected] = useState<string[]>([]);
  const [methodKind, setMethodKind] = useState<MethodKind>("series_mean");
  const [span, setSpan] = useState(2);
  const [useAllSpan, setUseAllSpan] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const buildMethod = (): ReplaceMissingMethod => {
    switch (methodKind) {
      case "series_mean":
        return { kind: "series_mean" };
      case "mean_of_nearby_points":
        return { kind: "mean_of_nearby_points", span: useAllSpan ? null : Math.max(1, span) };
      case "median_of_nearby_points":
        return { kind: "median_of_nearby_points", span: useAllSpan ? null : Math.max(1, span) };
      case "linear_interpolation":
        return { kind: "linear_interpolation" };
      case "linear_trend_at_point":
        return { kind: "linear_trend_at_point" };
    }
  };

  const handleOk = async () => {
    setError(null);
    setBusy(true);
    try {
      const method = buildMethod();
      const resp = await tauriApi.transformReplaceMissing({
        entries: selected.map((v) => ({
          source_variable: v,
          target_variable: null,
          method,
        })),
      });
      await applySnapshot(resp.snapshot);
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Replace Missing Values"
      open={activeDialog === "replace_missing"}
      onClose={closeDialog}
      onOk={handleOk}
      buildPasteRequest={() =>
        selected.length > 0
          ? {
              operation: "replace_missing",
              config: {
                entries: selected.map((v) => ({
                  source_variable: v,
                  target_variable: null,
                  method: buildMethod(),
                })),
              },
            }
          : null
      }
      onReset={() => {
        setSelected([]);
        setMethodKind("series_mean");
        setError(null);
      }}
      busy={busy}
      error={error}
      okDisabled={selected.length === 0}
    >
      <div className="space-y-3">
        <VariableTransferList
          variables={variableList}
          sourceFilter="numeric"
          buckets={[
            {
              id: "rmv",
              label: "New Variable(s) from:",
              mode: "multiple",
              filter: "numeric",
              selected,
              onChange: setSelected,
            },
          ]}
        />

        <div className="grid grid-cols-12 items-end gap-3">
          <label className="col-span-7 flex flex-col gap-1">
            <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
              Method:
            </span>
            <select
              value={methodKind}
              onChange={(e) => setMethodKind(e.target.value as MethodKind)}
              className="h-7 rounded-sm border px-2"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            >
              <option value="series_mean">Series mean (SMEAN)</option>
              <option value="mean_of_nearby_points">Mean of nearby points (MEAN)</option>
              <option value="median_of_nearby_points">Median of nearby points (MEDIAN)</option>
              <option value="linear_interpolation">Linear interpolation (LINT)</option>
              <option value="linear_trend_at_point">Linear trend at point (TREND)</option>
            </select>
          </label>

          {(methodKind === "mean_of_nearby_points" || methodKind === "median_of_nearby_points") && (
            <div className="col-span-5 flex items-center gap-2">
              <label className="flex items-center gap-1 text-[12.5px]">
                <input
                  type="checkbox"
                  checked={useAllSpan}
                  onChange={(e) => setUseAllSpan(e.target.checked)}
                />
                <span>All</span>
              </label>
              <input
                type="number"
                min={1}
                disabled={useAllSpan}
                value={span}
                onChange={(e) => setSpan(Number(e.target.value))}
                className="h-7 w-20 rounded-sm border px-2 disabled:opacity-45"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
            </div>
          )}
        </div>
      </div>
    </SpssDialogShell>
  );
};
