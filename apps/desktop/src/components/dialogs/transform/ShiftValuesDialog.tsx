import React, { useEffect, useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import { SpssDialogShell } from "../shared/SpssDialogShell";

export const ShiftValuesDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const [sourceVar, setSourceVar] = useState("");
  const [targetVar, setTargetVar] = useState("");
  const [dir, setDir] = useState<"lag" | "lead">("lag");
  const [steps, setSteps] = useState(1);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const open = activeDialog === "shift_values";

  useEffect(() => {
    if (open && !sourceVar && variableList[0]) {
      setSourceVar(variableList[0].name);
      setTargetVar(`${variableList[0].name}_lag1`);
    }
  }, [open, sourceVar, variableList]);

  const handleOk = async () => {
    setError(null);
    setBusy(true);
    try {
      const resp = await tauriApi.transformShiftValues({
        source_variable: sourceVar,
        target_variable: targetVar.trim(),
        direction: { kind: dir, steps: Math.max(1, steps) },
        target_label: null,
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
      title="Shift Values (Lag / Lead)"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      buildPasteRequest={() =>
        sourceVar && targetVar.trim()
          ? {
              operation: "shift_values",
              config: {
                source_variable: sourceVar,
                target_variable: targetVar.trim(),
                direction: { kind: dir, steps: Math.max(1, steps) },
                target_label: null,
              },
            }
          : null
      }
      busy={busy}
      error={error}
      okDisabled={!sourceVar || !targetVar.trim()}
      maxWidthClass="max-w-[440px]"
    >
      <div className="space-y-3">
        <label className="flex flex-col gap-1">
          <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
            Source Variable:
          </span>
          <select
            value={sourceVar}
            onChange={(e) => {
              setSourceVar(e.target.value);
              setTargetVar(`${e.target.value}_${dir}${steps}`);
            }}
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

        <label className="flex flex-col gap-1">
          <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
            New Variable Name:
          </span>
          <input
            type="text"
            value={targetVar}
            onChange={(e) => setTargetVar(e.target.value)}
            className="h-7 rounded-sm border px-2"
            style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
          />
        </label>

        <div className="flex items-center gap-4">
          <label className="flex items-center gap-1.5">
            <input
              type="radio"
              checked={dir === "lag"}
              onChange={() => {
                setDir("lag");
                if (sourceVar) setTargetVar(`${sourceVar}_lag${steps}`);
              }}
            />
            <span>Lag (previous case)</span>
          </label>
          <label className="flex items-center gap-1.5">
            <input
              type="radio"
              checked={dir === "lead"}
              onChange={() => {
                setDir("lead");
                if (sourceVar) setTargetVar(`${sourceVar}_lead${steps}`);
              }}
            />
            <span>Lead (next case)</span>
          </label>
        </div>

        <label className="flex flex-col gap-1">
          <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
            Number of cases to shift:
          </span>
          <input
            type="number"
            min={1}
            max={1000}
            value={steps}
            onChange={(e) => setSteps(Math.max(1, Number(e.target.value)))}
            className="h-7 w-28 rounded-sm border px-2"
            style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
          />
        </label>
      </div>
    </SpssDialogShell>
  );
};
