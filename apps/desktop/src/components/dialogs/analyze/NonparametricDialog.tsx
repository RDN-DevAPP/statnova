import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const NonparametricDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const isOne = activeDialog === "analyze_npar_one_sample";
  const isInd = activeDialog === "analyze_npar_independent";
  const isRel = activeDialog === "analyze_npar_related";
  const open = isOne || isInd || isRel;

  // One-sample
  const [oneVars, setOneVars] = useState<string[]>([]);
  const [oneTest, setOneTest] = useState<"chi_square" | "binomial" | "runs" | "ks">("chi_square");
  const [testProp, setTestProp] = useState("0.5");
  const [ksDist, setKsDist] = useState<"normal" | "uniform" | "poisson" | "exponential">("normal");

  // Independent
  const [indTestVars, setIndTestVars] = useState<string[]>([]);
  const [groupVar, setGroupVar] = useState<string[]>([]);
  const [indTest, setIndTest] = useState<
    "mann_whitney" | "ks" | "kruskal_wallis" | "median" | "jonckheere"
  >("mann_whitney");
  const [indPostHoc, setIndPostHoc] = useState(true);

  // Related
  const [relVars, setRelVars] = useState<string[]>([]);
  const [relTest, setRelTest] = useState<
    "wilcoxon" | "sign" | "mcnemar" | "friedman" | "kendall_w" | "cochran"
  >("wilcoxon");
  const [relPostHoc, setRelPostHoc] = useState(true);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const buildReq = (): { procedureId: string; params: ProcedureParams } | null => {
    if (isOne) {
      if (oneVars.length === 0) return null;
      return {
        procedureId: "base.npar_one_sample",
        params: buildProcParams({
          variables: oneVars,
          test: oneTest,
          test_proportion: parseFloat(testProp) || 0.5,
          distribution: ksDist,
        }),
      };
    }
    if (isInd) {
      if (indTestVars.length === 0 || groupVar.length === 0) return null;
      return {
        procedureId: "base.npar_independent",
        params: buildProcParams({
          test_vars: indTestVars,
          grouping_var: groupVar[0],
          test: indTest,
          post_hoc: indPostHoc,
        }),
      };
    }
    if (isRel) {
      if (relVars.length < 2) return null;
      return {
        procedureId: "base.npar_related",
        params: buildProcParams({
          variables: relVars,
          test: relTest,
          post_hoc: relPostHoc,
        }),
      };
    }
    return null;
  };

  const handleReset = () => {
    setOneVars([]);
    setOneTest("chi_square");
    setTestProp("0.5");
    setKsDist("normal");
    setIndTestVars([]);
    setGroupVar([]);
    setIndTest("mann_whitney");
    setIndPostHoc(true);
    setRelVars([]);
    setRelTest("wilcoxon");
    setRelPostHoc(true);
    setError(null);
  };

  const handleOk = async () => {
    const req = buildReq();
    if (!req) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(req.procedureId, req.params);
      pushToast("Uji Nonparametrik selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const title = isOne
    ? "Nonparametric Tests — One Sample"
    : isInd
      ? "Nonparametric Tests — Independent Samples"
      : "Nonparametric Tests — Related Samples";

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
      helpText="Rangkaian lengkap uji nonparametrik SPSS: Chi-Square GoF, Binomial, Runs, KS, Mann-Whitney U, Kruskal-Wallis + Dunn, Median, Jonckheere-Terpstra, Wilcoxon, Sign, McNemar, Friedman, Kendall's W, dan Cochran's Q."
    >
      <div className="flex flex-col gap-3">
        {isOne && (
          <>
            <VariableTransferList
              variables={variables}
              sourceFilter={oneTest === "chi_square" || oneTest === "binomial" ? "all" : "numeric"}
              buckets={[
                {
                  id: "vars",
                  label: "Test Variable List:",
                  mode: "multiple",
                  filter: oneTest === "chi_square" || oneTest === "binomial" ? "all" : "numeric",
                  selected: oneVars,
                  onChange: setOneVars,
                  heightClass: "h-40",
                },
              ]}
            />
            <div
              className="grid grid-cols-2 gap-3 rounded-sm border p-2.5"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <label className="flex flex-col gap-1 text-[12.5px]">
                <span className="font-semibold">Test Type:</span>
                <select
                  value={oneTest}
                  onChange={(e) => setOneTest(e.target.value as typeof oneTest)}
                  className="h-6 rounded-sm border px-1.5"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                >
                  <option value="chi_square">Chi-Square Goodness-of-Fit</option>
                  <option value="binomial">Binomial (Exact)</option>
                  <option value="runs">Runs Test (Wald-Wolfowitz)</option>
                  <option value="ks">One-Sample Kolmogorov-Smirnov</option>
                </select>
              </label>
              {oneTest === "binomial" && (
                <label className="flex flex-col gap-1 text-[12.5px]">
                  <span className="font-semibold">Test Proportion (0–1):</span>
                  <input
                    type="number"
                    step="0.05"
                    min={0.01}
                    max={0.99}
                    value={testProp}
                    onChange={(e) => setTestProp(e.target.value)}
                    className="h-6 rounded-sm border px-1.5"
                    style={{
                      backgroundColor: "var(--snv-surface)",
                      borderColor: "var(--snv-border)",
                    }}
                  />
                </label>
              )}
              {oneTest === "ks" && (
                <label className="flex flex-col gap-1 text-[12.5px]">
                  <span className="font-semibold">Test Distribution:</span>
                  <select
                    value={ksDist}
                    onChange={(e) => setKsDist(e.target.value as typeof ksDist)}
                    className="h-6 rounded-sm border px-1.5"
                    style={{
                      backgroundColor: "var(--snv-surface)",
                      borderColor: "var(--snv-border)",
                    }}
                  >
                    <option value="normal">Normal</option>
                    <option value="uniform">Uniform</option>
                    <option value="poisson">Poisson</option>
                    <option value="exponential">Exponential</option>
                  </select>
                </label>
              )}
            </div>
          </>
        )}

        {isInd && (
          <>
            <VariableTransferList
              variables={variables}
              buckets={[
                {
                  id: "tv",
                  label: "Test Variable List (Numeric):",
                  mode: "multiple",
                  filter: "numeric",
                  selected: indTestVars,
                  onChange: setIndTestVars,
                  heightClass: "h-28",
                },
                {
                  id: "gv",
                  label: "Grouping Variable:",
                  mode: "single",
                  filter: "all",
                  selected: groupVar,
                  onChange: setGroupVar,
                },
              ]}
            />
            <div
              className="flex flex-wrap items-center justify-between gap-3 rounded-sm border p-2.5"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <label className="flex items-center gap-2">
                <span className="font-semibold">Test Type:</span>
                <select
                  value={indTest}
                  onChange={(e) => setIndTest(e.target.value as typeof indTest)}
                  className="h-6 rounded-sm border px-1.5"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                >
                  <option value="mann_whitney">Mann-Whitney U (2 Independent Samples)</option>
                  <option value="ks">Kolmogorov-Smirnov Z (2 Independent)</option>
                  <option value="kruskal_wallis">Kruskal-Wallis H (K Independent)</option>
                  <option value="median">Mood&apos;s Median Test</option>
                  <option value="jonckheere">Jonckheere-Terpstra Test</option>
                </select>
              </label>
              {indTest === "kruskal_wallis" && (
                <label className="flex items-center gap-1.5">
                  <input
                    type="checkbox"
                    checked={indPostHoc}
                    onChange={(e) => setIndPostHoc(e.target.checked)}
                  />
                  <span>Dunn-Bonferroni pairwise post-hoc</span>
                </label>
              )}
            </div>
          </>
        )}

        {isRel && (
          <>
            <VariableTransferList
              variables={variables}
              sourceFilter="numeric"
              buckets={[
                {
                  id: "vars",
                  label: "Test Variables (min 2):",
                  mode: "multiple",
                  filter: "numeric",
                  selected: relVars,
                  onChange: setRelVars,
                  heightClass: "h-40",
                },
              ]}
            />
            <div
              className="flex flex-wrap items-center justify-between gap-3 rounded-sm border p-2.5"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <label className="flex items-center gap-2">
                <span className="font-semibold">Test Type:</span>
                <select
                  value={relTest}
                  onChange={(e) => setRelTest(e.target.value as typeof relTest)}
                  className="h-6 rounded-sm border px-1.5"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                >
                  <option value="wilcoxon">Wilcoxon Signed-Rank (2 Related)</option>
                  <option value="sign">Sign Test (2 Related)</option>
                  <option value="mcnemar">McNemar Test (2 Dichotomous)</option>
                  <option value="friedman">Friedman Test (K Related)</option>
                  <option value="kendall_w">Kendall&apos;s W</option>
                  <option value="cochran">Cochran&apos;s Q (K Dichotomous)</option>
                </select>
              </label>
              {(relTest === "friedman" || relTest === "kendall_w") && (
                <label className="flex items-center gap-1.5">
                  <input
                    type="checkbox"
                    checked={relPostHoc}
                    onChange={(e) => setRelPostHoc(e.target.checked)}
                  />
                  <span>Pairwise Bonferroni post-hoc</span>
                </label>
              )}
            </div>
          </>
        )}
      </div>
    </SpssDialogShell>
  );
};
