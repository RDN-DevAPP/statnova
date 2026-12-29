import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

type CsTab = "descriptives" | "frequencies" | "crosstabs" | "glm" | "logistic";

export const ComplexSamplesDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_complex_samples");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [tab, setTab] = useState<CsTab>("descriptives");
  const [strata, setStrata] = useState("");
  const [cluster, setCluster] = useState("");
  const [weight, setWeight] = useState("");
  const [vars, setVars] = useState<string[]>([]);
  const [depVar, setDepVar] = useState<string[]>([]);
  const [colVar, setColVar] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const procedureId =
    tab === "descriptives"
      ? "addons.cs_descriptives"
      : tab === "frequencies"
        ? "addons.cs_frequencies"
        : tab === "crosstabs"
          ? "addons.cs_crosstabs"
          : tab === "glm"
            ? "addons.cs_glm"
            : "addons.cs_logistic";

  const canRun =
    tab === "descriptives" || tab === "frequencies"
      ? vars.length >= 1
      : tab === "crosstabs"
        ? depVar.length === 1 && colVar.length === 1
        : depVar.length === 1 && vars.length >= 1;

  const buildParams = (): ProcedureParams => {
    const plan = {
      ...(strata ? { strata_var: strata } : {}),
      ...(cluster ? { cluster_var: cluster } : {}),
      ...(weight ? { weight_var: weight } : {}),
    };
    if (tab === "descriptives" || tab === "frequencies") {
      return buildProcParams({ ...plan, variables: vars });
    }
    if (tab === "crosstabs") {
      return buildProcParams({ ...plan, row_var: depVar[0], col_var: colVar[0] });
    }
    return buildProcParams({ ...plan, dependent_var: depVar[0], covariates: vars });
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(procedureId, buildParams());
      pushToast("Complex Samples selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Complex Samples (Taylor Linearization)"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={() => {
        setVars([]);
        setDepVar([]);
        setColVar([]);
        setError(null);
      }}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() => (canRun ? { procedureId, params: buildParams() } : null)}
      helpText="Analisis survei kompleks (Strata, Cluster/PSU, Weight) berbasis Taylor Series Linearization, DEFF/DEFT, dan Rao-Scott F."
    >
      <div className="space-y-3 text-xs">
        <div className="flex flex-wrap gap-1 border-b border-slate-200 dark:border-slate-700 pb-2">
          {(
            [
              ["descriptives", "Descriptives"],
              ["frequencies", "Frequencies"],
              ["crosstabs", "Crosstabs"],
              ["glm", "CS GLM"],
              ["logistic", "CS Logistic"],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              onClick={() => setTab(id)}
              className={`px-2 py-1 rounded font-medium ${
                tab === id
                  ? "bg-blue-600 text-white"
                  : "bg-slate-100 dark:bg-slate-800 text-slate-700 dark:text-slate-300"
              }`}
            >
              {label}
            </button>
          ))}
        </div>

        <div className="grid grid-cols-3 gap-2 bg-slate-50 dark:bg-slate-800/50 p-2 rounded border border-slate-200 dark:border-slate-700">
          <label className="flex flex-col gap-1">
            <span>Strata (optional):</span>
            <select value={strata} onChange={(e) => setStrata(e.target.value)} className="border rounded px-1 py-0.5 bg-white dark:bg-slate-800">
              <option value="">-- None --</option>
              {variables.map((v) => <option key={v.name} value={v.name}>{v.name}</option>)}
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span>Cluster / PSU (optional):</span>
            <select value={cluster} onChange={(e) => setCluster(e.target.value)} className="border rounded px-1 py-0.5 bg-white dark:bg-slate-800">
              <option value="">-- None --</option>
              {variables.map((v) => <option key={v.name} value={v.name}>{v.name}</option>)}
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span>Sample Weight (optional):</span>
            <select value={weight} onChange={(e) => setWeight(e.target.value)} className="border rounded px-1 py-0.5 bg-white dark:bg-slate-800">
              <option value="">-- Equal (1.0) --</option>
              {variables.filter((v) => v.var_type.kind === "numeric").map((v) => <option key={v.name} value={v.name}>{v.name}</option>)}
            </select>
          </label>
        </div>

        <VariableTransferList
          variables={variables}
          sourceFilter="all"
          buckets={[
            ...(tab === "descriptives" || tab === "frequencies"
              ? [
                  {
                    id: "vars",
                    label: "Analysis Variables:",
                    mode: "multiple" as const,
                    filter: tab === "descriptives" ? ("numeric" as const) : ("all" as const),
                    selected: vars,
                    onChange: setVars,
                    heightClass: "h-28",
                  },
                ]
              : tab === "crosstabs"
                ? [
                    { id: "r", label: "Row Variable:", mode: "single" as const, filter: "all" as const, selected: depVar, onChange: setDepVar, heightClass: "h-12" },
                    { id: "c", label: "Column Variable:", mode: "single" as const, filter: "all" as const, selected: colVar, onChange: setColVar, heightClass: "h-12" },
                  ]
                : [
                    { id: "dep", label: "Dependent Variable:", mode: "single" as const, filter: "all" as const, selected: depVar, onChange: setDepVar, heightClass: "h-12" },
                    { id: "covs", label: "Covariates (numeric):", mode: "multiple" as const, filter: "numeric" as const, selected: vars, onChange: setVars, heightClass: "h-20" },
                  ]),
          ]}
        />
      </div>
    </SpssDialogShell>
  );
};
