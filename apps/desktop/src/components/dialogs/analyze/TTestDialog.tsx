import React, { useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const TTestDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const isOne = activeDialog === "analyze_one_sample_t";
  const isInd = activeDialog === "analyze_independent_t";
  const isPaired = activeDialog === "analyze_paired_t";
  const open = isOne || isInd || isPaired;

  // One-Sample
  const [oneVars, setOneVars] = useState<string[]>([]);
  const [testValue, setTestValue] = useState("0");

  // Independent-Samples
  const [indTestVars, setIndTestVars] = useState<string[]>([]);
  const [groupVar, setGroupVar] = useState<string[]>([]);
  const [useCutPoint, setUseCutPoint] = useState(false);
  const [group1, setGroup1] = useState("1");
  const [group2, setGroup2] = useState("2");
  const [cutPoint, setCutPoint] = useState("0");

  // Paired-Samples
  const [pairLeft, setPairLeft] = useState("");
  const [pairRight, setPairRight] = useState("");
  const [pairs, setPairs] = useState<[string, string][]>([]);

  const [confLevel, setConfLevel] = useState("95");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const numericVars = variables.filter((v) => v.var_type.kind !== "string");

  const buildReq = (): { procedureId: string; params: ProcedureParams } | null => {
    const conf = (parseFloat(confLevel) || 95) / 100;
    if (isOne) {
      if (oneVars.length === 0) return null;
      return {
        procedureId: "base.one_sample_t",
        params: buildProcParams({
          variables: oneVars,
          test_value: parseFloat(testValue) || 0,
          confidence_level: conf,
        }),
      };
    }
    if (isInd) {
      if (indTestVars.length === 0 || groupVar.length === 0) return null;
      return {
        procedureId: "base.independent_t",
        params: buildProcParams({
          test_vars: indTestVars,
          grouping_var: groupVar[0],
          ...(useCutPoint
            ? { cut_point: parseFloat(cutPoint) || 0 }
            : { group1: group1.trim() || undefined, group2: group2.trim() || undefined }),
          confidence_level: conf,
        }),
      };
    }
    if (isPaired) {
      if (pairs.length === 0) return null;
      return {
        procedureId: "base.paired_t",
        params: buildProcParams({
          pairs: pairs.map(([a, b]) => `${a}:${b}`),
          confidence_level: conf,
        }),
      };
    }
    return null;
  };

  const handleReset = () => {
    setOneVars([]);
    setTestValue("0");
    setIndTestVars([]);
    setGroupVar([]);
    setUseCutPoint(false);
    setGroup1("1");
    setGroup2("2");
    setCutPoint("0");
    setPairs([]);
    setPairLeft("");
    setPairRight("");
    setConfLevel("95");
    setError(null);
  };

  const handleAddPair = () => {
    if (!pairLeft || !pairRight || pairLeft === pairRight) return;
    setPairs((prev) => [...prev, [pairLeft, pairRight]]);
  };

  const handleOk = async () => {
    const req = buildReq();
    if (!req) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(
        req.procedureId,
        req.params,
        undefined,
        (parseFloat(confLevel) || 95) / 100,
      );
      pushToast("T-Test selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const title = isOne
    ? "One-Sample T Test"
    : isInd
      ? "Independent-Samples T Test"
      : "Paired-Samples T Test";

  return (
    <SpssDialogShell
      title={title}
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={buildReq() === null}
      busy={busy}
      error={error}
      buildProcedurePaste={buildReq}
      helpText="Uji t parametrik lengkap dengan Confidence Interval, Levene/Welch (untuk Independent), serta Effect Sizes (Cohen's d, Hedges' g, Glass's Delta)."
    >
      <div className="flex flex-col gap-3">
        {isOne && (
          <>
            <VariableTransferList
              variables={variables}
              sourceFilter="numeric"
              buckets={[
                {
                  id: "vars",
                  label: "Test Variable(s):",
                  mode: "multiple",
                  filter: "numeric",
                  selected: oneVars,
                  onChange: setOneVars,
                  heightClass: "h-40",
                },
              ]}
            />
            <div
              className="flex flex-wrap items-center gap-4 rounded-sm border p-2.5"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <label className="flex items-center gap-2">
                <span className="font-medium">Test Value:</span>
                <input
                  type="number"
                  step="any"
                  value={testValue}
                  onChange={(e) => setTestValue(e.target.value)}
                  className="h-6 w-24 rounded-sm border px-1.5"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                />
              </label>
              <label className="flex items-center gap-2">
                <span>Confidence Interval (%):</span>
                <input
                  type="number"
                  min={50}
                  max={99.9}
                  value={confLevel}
                  onChange={(e) => setConfLevel(e.target.value)}
                  className="h-6 w-16 rounded-sm border px-1.5"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                />
              </label>
            </div>
          </>
        )}

        {isInd && (
          <>
            <VariableTransferList
              variables={variables}
              buckets={[
                {
                  id: "test_vars",
                  label: "Test Variable(s) (Numeric):",
                  mode: "multiple",
                  filter: "numeric",
                  selected: indTestVars,
                  onChange: setIndTestVars,
                  heightClass: "h-28",
                },
                {
                  id: "grp",
                  label: "Grouping Variable:",
                  mode: "single",
                  filter: "all",
                  selected: groupVar,
                  onChange: setGroupVar,
                },
              ]}
            />
            <div
              className="flex flex-col gap-2 rounded-sm border p-2.5"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <span className="text-[12.5px] font-semibold">Define Groups</span>
              <div className="flex flex-wrap items-center gap-4">
                <label className="flex items-center gap-1.5">
                  <input
                    type="radio"
                    checked={!useCutPoint}
                    onChange={() => setUseCutPoint(false)}
                  />
                  <span>Use specified values:</span>
                </label>
                <input
                  type="text"
                  disabled={useCutPoint}
                  value={group1}
                  onChange={(e) => setGroup1(e.target.value)}
                  placeholder="Group 1"
                  className="h-6 w-20 rounded-sm border px-1.5 disabled:opacity-45"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                />
                <input
                  type="text"
                  disabled={useCutPoint}
                  value={group2}
                  onChange={(e) => setGroup2(e.target.value)}
                  placeholder="Group 2"
                  className="h-6 w-20 rounded-sm border px-1.5 disabled:opacity-45"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                />
              </div>
              <div className="flex flex-wrap items-center gap-3">
                <label className="flex items-center gap-1.5">
                  <input
                    type="radio"
                    checked={useCutPoint}
                    onChange={() => setUseCutPoint(true)}
                  />
                  <span>Cut point (&gt;= vs &lt;):</span>
                </label>
                <input
                  type="number"
                  step="any"
                  disabled={!useCutPoint}
                  value={cutPoint}
                  onChange={(e) => setCutPoint(e.target.value)}
                  className="h-6 w-24 rounded-sm border px-1.5 disabled:opacity-45"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                />
                <label className="ml-auto flex items-center gap-1.5">
                  <span>CI (%):</span>
                  <input
                    type="number"
                    min={50}
                    max={99.9}
                    value={confLevel}
                    onChange={(e) => setConfLevel(e.target.value)}
                    className="h-6 w-16 rounded-sm border px-1.5"
                    style={{
                      backgroundColor: "var(--snv-surface)",
                      borderColor: "var(--snv-border)",
                    }}
                  />
                </label>
              </div>
            </div>
          </>
        )}

        {isPaired && (
          <div className="flex flex-col gap-2.5">
            <div className="flex flex-wrap items-end gap-2">
              <label className="flex flex-1 flex-col gap-0.5 text-[12.5px]">
                <span>Variable 1 (Pre):</span>
                <select
                  value={pairLeft}
                  onChange={(e) => setPairLeft(e.target.value)}
                  className="h-7 rounded-sm border px-1.5 text-[12px]"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                >
                  <option value="">-- Pilih variabel --</option>
                  {numericVars.map((v) => (
                    <option key={v.name} value={v.name}>
                      {v.name}
                    </option>
                  ))}
                </select>
              </label>
              <label className="flex flex-1 flex-col gap-0.5 text-[12.5px]">
                <span>Variable 2 (Post):</span>
                <select
                  value={pairRight}
                  onChange={(e) => setPairRight(e.target.value)}
                  className="h-7 rounded-sm border px-1.5 text-[12px]"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                >
                  <option value="">-- Pilih variabel --</option>
                  {numericVars.map((v) => (
                    <option key={v.name} value={v.name}>
                      {v.name}
                    </option>
                  ))}
                </select>
              </label>
              <button
                type="button"
                disabled={!pairLeft || !pairRight || pairLeft === pairRight}
                onClick={handleAddPair}
                className="flex h-7 items-center gap-1 rounded-sm border px-2.5 text-[13px] hover:bg-[var(--snv-chrome-hover)] disabled:opacity-40"
                style={{ borderColor: "var(--snv-border)" }}
              >
                <Plus className="h-3.5 w-3.5" />
                <span>Add Pair</span>
              </button>
            </div>

            <div
              className="min-h-[120px] rounded-sm border p-2"
              style={{
                backgroundColor: "var(--snv-surface-muted)",
                borderColor: "var(--snv-border)",
              }}
            >
              {pairs.length === 0 ? (
                <div className="text-[12.5px] italic" style={{ color: "var(--snv-text-subtle)" }}>
                  Tambahkan minimal 1 pasangan variabel (Variable 1 — Variable 2).
                </div>
              ) : (
                pairs.map(([a, b], idx) => (
                  <div
                    key={`${a}-${b}-${idx}`}
                    className="flex items-center justify-between border-b py-1 text-[12px] last:border-b-0"
                    style={{ borderColor: "var(--snv-border)" }}
                  >
                    <span>
                      <strong>Pair {idx + 1}:</strong> {a} — {b}
                    </span>
                    <button
                      type="button"
                      onClick={() => setPairs((prev) => prev.filter((_, i) => i !== idx))}
                      className="rounded-sm p-0.5 text-red-600 dark:text-red-400 hover:bg-[var(--snv-chrome-hover)]"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                ))
              )}
            </div>
          </div>
        )}
      </div>
    </SpssDialogShell>
  );
};
