import React, { useEffect, useRef, useState } from "react";
import { CheckCircle2, AlertCircle } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import { MeasureIcon } from "../../editor/MeasureIcon";
import { SpssDialogShell } from "../shared/SpssDialogShell";

const FUNCTION_GROUPS: Record<string, string[]> = {
  Arithmetic: ["ABS(?)", "SQRT(?)", "LN(?)", "LG10(?)", "EXP(?)", "MOD(?, ?)", "RND(?)", "TRUNC(?)"],
  Statistical: ["SUM(?, ?)", "MEAN(?, ?)", "MEAN.2(?, ?, ?)", "SD(?, ?)", "VARIANCE(?, ?)", "MIN(?, ?)", "MAX(?, ?)", "MEDIAN(?, ?)"],
  Missing: ["SYSMIS(?)", "MISSING(?)", "VALUE(?)", "NMISS(?, ?)", "NVALID(?, ?)", "ANY(?, ?, ?)", "RANGE(?, ?, ?)"],
  String: ["LOWER(?)", "UPCASE(?)", "CHAR.LENGTH(?)", "SUBSTR(?, 1, 4)", "CONCAT(?, ?)", "TRIM(?)", "REPLACE(?, '', '')", "CHAR.INDEX(?, '')", "NUMBER(?)", "STRING(?, 2)"],
  Random: ["RV.UNIFORM(0, 1)", "RV.NORMAL(0, 1)", "RV.BERNOULLI(0.5)", "RV.POISSON(1)"],
  "Date/Time": ["XDATE.YEAR(?)", "XDATE.MONTH(?)", "XDATE.MDAY(?)", "DATEDIFF(?, ?, 'days')"],
};

const KEYPAD = ["+", "-", "*", "/", "**", "(", ")", "<", "<=", ">", ">=", "=", "<>", "AND", "OR", "NOT"];

export const ComputeVariableDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const [targetVar, setTargetVar] = useState("");
  const [targetLabel, setTargetLabel] = useState("");
  const [targetKind, setTargetKind] = useState<"numeric" | "string">("numeric");
  const [stringWidth, setStringWidth] = useState(32);
  const [expression, setExpression] = useState("");
  const [ifEnabled, setIfEnabled] = useState(false);
  const [ifCondition, setIfCondition] = useState("");
  const [seedText, setSeedText] = useState("");
  const [fnGroup, setFnGroup] = useState<string>("Arithmetic");
  const [liveValid, setLiveValid] = useState<{ ok: boolean; msg: string | null }>({
    ok: true,
    msg: null,
  });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const exprRef = useRef<HTMLTextAreaElement>(null);

  const open = activeDialog === "compute";

  useEffect(() => {
    if (!open || !expression.trim()) {
      setLiveValid({ ok: true, msg: null });
      return;
    }
    const timer = setTimeout(() => {
      void tauriApi
        .transformValidateExpression(expression)
        .then((res) => setLiveValid({ ok: res.valid, msg: res.error }))
        .catch(() => {});
    }, 220);
    return () => clearTimeout(timer);
  }, [open, expression]);

  const insertAtCursor = (snippet: string) => {
    const el = exprRef.current;
    if (!el) {
      setExpression((prev) => (prev ? `${prev} ${snippet}` : snippet));
      return;
    }
    const start = el.selectionStart ?? expression.length;
    const end = el.selectionEnd ?? expression.length;
    const next = expression.slice(0, start) + snippet + expression.slice(end);
    setExpression(next);
    setTimeout(() => {
      el.focus();
      const pos = start + snippet.length;
      el.setSelectionRange(pos, pos);
    }, 0);
  };

  const reset = () => {
    setTargetVar("");
    setTargetLabel("");
    setTargetKind("numeric");
    setExpression("");
    setIfEnabled(false);
    setIfCondition("");
    setSeedText("");
    setError(null);
  };

  const handleOk = async () => {
    setError(null);
    if (!targetVar.trim()) {
      setError("Masukkan nama Target Variable.");
      return;
    }
    if (!expression.trim()) {
      setError("Masukkan Numeric/String Expression.");
      return;
    }
    const seed = seedText.trim() ? Number.parseInt(seedText.trim(), 10) : null;
    setBusy(true);
    try {
      const resp = await tauriApi.transformComputeVariable({
        target_variable: targetVar.trim(),
        target_label: targetLabel.trim() || null,
        target_type:
          targetKind === "string"
            ? { kind: "string", max_bytes: Math.max(1, stringWidth) }
            : { kind: "numeric" },
        expression: expression.trim(),
        if_condition: ifEnabled && ifCondition.trim() ? ifCondition.trim() : null,
        random_seed: seed !== null && Number.isFinite(seed) ? seed : null,
      });
      await applySnapshot(resp.snapshot);
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const syntaxPreview = `${ifEnabled && ifCondition.trim() ? `IF (${ifCondition.trim()}) ` : "COMPUTE "}${targetVar || "target"} = ${expression || "..."}.\nEXECUTE.`;

  return (
    <SpssDialogShell
      title="Compute Variable"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={reset}
      syntaxPreview={syntaxPreview}
      buildPasteRequest={() =>
        targetVar.trim() && expression.trim()
          ? {
              operation: "compute",
              config: {
                target_variable: targetVar.trim(),
                target_label: targetLabel.trim() || null,
                target_type:
                  targetKind === "string"
                    ? { kind: "string", max_bytes: Math.max(1, stringWidth) }
                    : { kind: "numeric" },
                expression: expression.trim(),
                if_condition: ifEnabled && ifCondition.trim() ? ifCondition.trim() : null,
                random_seed: null,
              },
            }
          : null
      }
      busy={busy}
      error={error}
      okDisabled={!targetVar.trim() || !expression.trim()}
      maxWidthClass="max-w-[780px]"
    >
      <div className="grid grid-cols-12 gap-3">
        {/* Left column: Target Variable + Variable list */}
        <div className="col-span-4 flex flex-col gap-2">
          <label className="flex flex-col gap-1">
            <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
              Target Variable:
            </span>
            <input
              type="text"
              value={targetVar}
              onChange={(e) => setTargetVar(e.target.value)}
              placeholder="mis. skor_total"
              className="h-7 rounded-sm border px-2 outline-none"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
          </label>

          <div className="grid grid-cols-2 gap-1.5">
            <select
              value={targetKind}
              onChange={(e) => setTargetKind(e.target.value as "numeric" | "string")}
              className="h-6 rounded-sm border px-1.5 text-[12.5px]"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            >
              <option value="numeric">Type: Numeric</option>
              <option value="string">Type: String</option>
            </select>
            {targetKind === "string" ? (
              <input
                type="number"
                min={1}
                max={32767}
                value={stringWidth}
                onChange={(e) => setStringWidth(Number(e.target.value))}
                placeholder="Width"
                className="h-6 rounded-sm border px-1.5 text-[12.5px]"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
            ) : (
              <input
                type="text"
                value={targetLabel}
                onChange={(e) => setTargetLabel(e.target.value)}
                placeholder="Label (opsional)"
                className="h-6 rounded-sm border px-1.5 text-[12.5px]"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
            )}
          </div>

          <span className="mt-1 text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
            Klik ganda variabel untuk menyisipkan:
          </span>
          <div
            className="h-44 overflow-y-auto rounded-sm border p-1"
            style={{ backgroundColor: "var(--snv-surface-muted)", borderColor: "var(--snv-border)" }}
          >
            {variableList.map((v) => (
              <button
                key={v.name}
                type="button"
                onDoubleClick={() => insertAtCursor(v.name)}
                className="flex w-full items-center gap-1.5 rounded-sm px-1.5 py-0.5 text-left text-[13px] hover:bg-[var(--snv-chrome-active)]"
              >
                <MeasureIcon measure={v.measure} varType={v.var_type} size={12} />
                <span className="truncate font-medium">{v.name}</span>
              </button>
            ))}
          </div>
        </div>

        {/* Right column: Expression Editor + Keypad + Functions + IF */}
        <div className="col-span-8 flex flex-col gap-2">
          <div className="flex items-center justify-between">
            <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
              Numeric / String Expression:
            </span>
            {expression.trim() && (
              <span
                className={`flex items-center gap-1 text-[12.5px] ${
                  liveValid.ok ? "text-emerald-600" : "text-red-600 dark:text-red-400"
                }`}
              >
                {liveValid.ok ? (
                  <>
                    <CheckCircle2 className="h-3.5 w-3.5" /> Sintaks valid
                  </>
                ) : (
                  <>
                    <AlertCircle className="h-3.5 w-3.5" /> {liveValid.msg}
                  </>
                )}
              </span>
            )}
          </div>
          <textarea
            ref={exprRef}
            rows={3}
            value={expression}
            onChange={(e) => setExpression(e.target.value)}
            placeholder="Contoh: MEAN.2(motivasi_x1, disiplin_x2) * 10"
            className="font-mono-code w-full rounded-sm border p-2 text-[12px] outline-none"
            style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
          />

          {/* Operator Keypad */}
          <div className="flex flex-wrap gap-1">
            {KEYPAD.map((op) => (
              <button
                key={op}
                type="button"
                onClick={() => insertAtCursor(` ${op} `)}
                className="min-w-[30px] rounded-sm border px-1.5 py-0.5 font-mono-code text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
                style={{ borderColor: "var(--snv-border)", backgroundColor: "var(--snv-chrome-bg)" }}
              >
                {op}
              </button>
            ))}
          </div>

          {/* Function Group & Functions */}
          <div className="grid grid-cols-2 gap-2">
            <div className="flex flex-col gap-1">
              <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
                Function Group:
              </span>
              <div
                className="h-28 overflow-y-auto rounded-sm border p-1"
                style={{ backgroundColor: "var(--snv-surface-muted)", borderColor: "var(--snv-border)" }}
              >
                {Object.keys(FUNCTION_GROUPS).map((g) => (
                  <button
                    key={g}
                    type="button"
                    onClick={() => setFnGroup(g)}
                    className="block w-full rounded-sm px-2 py-0.5 text-left text-[13px]"
                    style={{
                      backgroundColor: fnGroup === g ? "var(--snv-chrome-active)" : "transparent",
                    }}
                  >
                    {g}
                  </button>
                ))}
              </div>
            </div>

            <div className="flex flex-col gap-1">
              <span className="text-[12.5px] font-medium" style={{ color: "var(--snv-text-muted)" }}>
                Functions (klik ganda sisipkan):
              </span>
              <div
                className="h-28 overflow-y-auto rounded-sm border p-1"
                style={{ backgroundColor: "var(--snv-surface-muted)", borderColor: "var(--snv-border)" }}
              >
                {(FUNCTION_GROUPS[fnGroup] ?? []).map((fn) => (
                  <button
                    key={fn}
                    type="button"
                    onDoubleClick={() => insertAtCursor(fn)}
                    className="block w-full rounded-sm px-2 py-0.5 text-left font-mono-code text-[12.5px] hover:bg-[var(--snv-chrome-active)]"
                  >
                    {fn}
                  </button>
                ))}
              </div>
            </div>
          </div>

          {/* Optional IF condition & Seed */}
          <div className="grid grid-cols-12 items-center gap-2 pt-1">
            <label className="col-span-3 flex cursor-pointer items-center gap-1.5 text-[13px]">
              <input
                type="checkbox"
                checked={ifEnabled}
                onChange={(e) => setIfEnabled(e.target.checked)}
              />
              <span>If condition:</span>
            </label>
            <input
              type="text"
              disabled={!ifEnabled}
              value={ifCondition}
              onChange={(e) => setIfCondition(e.target.value)}
              placeholder="mis. gender = 1 AND usia >= 20"
              className="col-span-6 h-6 rounded-sm border px-2 font-mono-code text-[13px] disabled:opacity-45"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
            <input
              type="text"
              value={seedText}
              onChange={(e) => setSeedText(e.target.value)}
              placeholder="Seed (opsional)"
              className="col-span-3 h-6 rounded-sm border px-2 text-[13px]"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
          </div>
        </div>
      </div>
    </SpssDialogShell>
  );
};
