import React, { useEffect, useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

type ClusterMode = "twostep" | "kmeans" | "hierarchical";

export const ClusterAnalysisDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const open =
    activeDialog === "analyze_twostep_cluster" ||
    activeDialog === "analyze_kmeans_cluster" ||
    activeDialog === "analyze_hierarchical_cluster";
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [mode, setMode] = useState<ClusterMode>("kmeans");
  const [contVars, setContVars] = useState<string[]>([]);
  const [catVars, setCatVars] = useState<string[]>([]);
  const [numVars, setNumVars] = useState<string[]>([]);

  // TwoStep options
  const [tsDistance, setTsDistance] = useState("log_likelihood");
  const [tsCriterion, setTsCriterion] = useState("bic");
  const [tsAuto, setTsAuto] = useState(true);
  const [tsMaxK, setTsMaxK] = useState(15);
  const [tsFixedK, setTsFixedK] = useState(3);

  // K-Means options
  const [kmK, setKmK] = useState(3);
  const [kmInit, setKmInit] = useState("spss_maxmin");
  const [kmStd, setKmStd] = useState(false);
  const [kmMaxIter, setKmMaxIter] = useState(10);
  const [kmSaveDist, setKmSaveDist] = useState(false);

  // Hierarchical options
  const [hLinkage, setHLinkage] = useState("between_groups");
  const [hDistance, setHDistance] = useState("squared_euclidean");
  const [hStd, setHStd] = useState("none");
  const [hSaveK, setHSaveK] = useState(3);

  const [saveCluster, setSaveCluster] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (activeDialog === "analyze_twostep_cluster") setMode("twostep");
    else if (activeDialog === "analyze_kmeans_cluster") setMode("kmeans");
    else if (activeDialog === "analyze_hierarchical_cluster") setMode("hierarchical");
  }, [activeDialog]);

  const procedureId =
    mode === "twostep"
      ? "ml.twostep_cluster"
      : mode === "kmeans"
        ? "ml.kmeans"
        : "ml.hierarchical_cluster";

  const canRun =
    mode === "twostep" ? contVars.length > 0 || catVars.length > 0 : numVars.length > 0;

  const buildParams = (): ProcedureParams => {
    if (mode === "twostep") {
      return buildProcParams(
        {
          continuous_vars: contVars,
          categorical_vars: catVars,
          distance: tsDistance,
          criterion: tsCriterion,
          max_clusters: tsMaxK,
          ...(tsAuto ? {} : { fixed_clusters: tsFixedK }),
          save_cluster_membership: saveCluster,
        },
        new Set(["max_clusters", "fixed_clusters"]),
      );
    }
    if (mode === "kmeans") {
      return buildProcParams(
        {
          variables: numVars,
          n_clusters: kmK,
          init_method: kmInit,
          standardize: kmStd,
          max_iter: kmMaxIter,
          save_cluster_membership: saveCluster,
          save_distance: kmSaveDist,
        },
        new Set(["n_clusters", "max_iter"]),
      );
    }
    return buildProcParams(
      {
        variables: numVars,
        linkage: hLinkage,
        distance: hDistance,
        standardize: hStd,
        ...(saveCluster ? { save_n_clusters: hSaveK } : {}),
      },
      new Set(["save_n_clusters"]),
    );
  };

  const handleReset = () => {
    setContVars([]);
    setCatVars([]);
    setNumVars([]);
    setSaveCluster(false);
    setKmSaveDist(false);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(procedureId, buildParams());
      pushToast("Cluster Analysis selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Cluster Analysis"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() => (canRun ? { procedureId, params: buildParams() } : null)}
      helpText="TwoStep Cluster (campuran + auto-k BIC/AIC), K-Means Cluster (SPSS MaxMin/K-Means++), dan Hierarchical Cluster (7 linkage + Dendrogram)."
    >
      <div className="space-y-3 text-xs">
        <div className="flex gap-1 border-b border-slate-200 dark:border-slate-700 pb-2">
          {(
            [
              ["twostep", "TwoStep Cluster"],
              ["kmeans", "K-Means Cluster"],
              ["hierarchical", "Hierarchical Cluster"],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              onClick={() => setMode(id)}
              className={`px-2.5 py-1 rounded font-medium ${
                mode === id
                  ? "bg-blue-600 text-white"
                  : "bg-slate-100 dark:bg-slate-800 text-slate-700 dark:text-slate-300"
              }`}
            >
              {label}
            </button>
          ))}
        </div>

        {mode === "twostep" ? (
          <>
            <VariableTransferList
              variables={variables}
              sourceFilter="all"
              buckets={[
                {
                  id: "cont",
                  label: "Continuous Variables:",
                  mode: "multiple",
                  filter: "numeric",
                  selected: contVars,
                  onChange: setContVars,
                  heightClass: "h-20",
                },
                {
                  id: "cat",
                  label: "Categorical Variables:",
                  mode: "multiple",
                  filter: "all",
                  selected: catVars,
                  onChange: setCatVars,
                  heightClass: "h-20",
                },
              ]}
            />
            <div className="grid grid-cols-2 gap-3">
              <label className="flex flex-col gap-1">
                <span>Distance Measure:</span>
                <select
                  value={tsDistance}
                  onChange={(e) => setTsDistance(e.target.value)}
                  className="border border-slate-300 dark:border-slate-600 rounded px-2 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="log_likelihood">Log-Likelihood</option>
                  <option value="euclidean">Euclidean (Continuous only)</option>
                </select>
              </label>
              <label className="flex flex-col gap-1">
                <span>Clustering Criterion:</span>
                <select
                  value={tsCriterion}
                  onChange={(e) => setTsCriterion(e.target.value)}
                  className="border border-slate-300 dark:border-slate-600 rounded px-2 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="bic">Schwarz&apos;s Bayesian Criterion (BIC)</option>
                  <option value="aic">Akaike&apos;s Information Criterion (AIC)</option>
                </select>
              </label>
            </div>
            <div className="flex flex-wrap items-center gap-4">
              <label className="flex items-center gap-1.5">
                <input type="radio" checked={tsAuto} onChange={() => setTsAuto(true)} />
                <span>Auto max k:</span>
                <input
                  type="number"
                  min={2}
                  max={30}
                  disabled={!tsAuto}
                  value={tsMaxK}
                  onChange={(e) => setTsMaxK(Number(e.target.value))}
                  className="w-14 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800"
                />
              </label>
              <label className="flex items-center gap-1.5">
                <input type="radio" checked={!tsAuto} onChange={() => setTsAuto(false)} />
                <span>Fixed k:</span>
                <input
                  type="number"
                  min={2}
                  max={30}
                  disabled={tsAuto}
                  value={tsFixedK}
                  onChange={(e) => setTsFixedK(Number(e.target.value))}
                  className="w-14 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800"
                />
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={saveCluster}
                  onChange={(e) => setSaveCluster(e.target.checked)}
                />
                <span>Save membership (TSC_1)</span>
              </label>
            </div>
          </>
        ) : (
          <>
            <VariableTransferList
              variables={variables}
              sourceFilter="numeric"
              buckets={[
                {
                  id: "vars",
                  label: "Variables (numeric):",
                  mode: "multiple",
                  filter: "numeric",
                  selected: numVars,
                  onChange: setNumVars,
                  heightClass: "h-32",
                },
              ]}
            />
            {mode === "kmeans" ? (
              <div className="space-y-2">
                <div className="flex flex-wrap items-center gap-4">
                  <label className="flex items-center gap-1.5">
                    <span>Number of Clusters (k):</span>
                    <input
                      type="number"
                      min={2}
                      max={50}
                      value={kmK}
                      onChange={(e) => setKmK(Math.max(2, Number(e.target.value)))}
                      className="w-16 border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
                    />
                  </label>
                  <label className="flex items-center gap-1.5">
                    <span>Init:</span>
                    <select
                      value={kmInit}
                      onChange={(e) => setKmInit(e.target.value)}
                      className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
                    >
                      <option value="spss_maxmin">SPSS MaxMin</option>
                      <option value="kmeans_plus_plus">K-Means++</option>
                    </select>
                  </label>
                  <label className="flex items-center gap-1.5">
                    <span>Max Iter:</span>
                    <input
                      type="number"
                      min={1}
                      max={200}
                      value={kmMaxIter}
                      onChange={(e) => setKmMaxIter(Number(e.target.value))}
                      className="w-14 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800"
                    />
                  </label>
                </div>
                <div className="flex flex-wrap items-center gap-4">
                  <label className="flex items-center gap-1.5">
                    <input
                      type="checkbox"
                      checked={kmStd}
                      onChange={(e) => setKmStd(e.target.checked)}
                    />
                    <span>Standardize (Z-scores)</span>
                  </label>
                  <label className="flex items-center gap-1.5">
                    <input
                      type="checkbox"
                      checked={saveCluster}
                      onChange={(e) => setSaveCluster(e.target.checked)}
                    />
                    <span>Save cluster (QCL_1)</span>
                  </label>
                  <label className="flex items-center gap-1.5">
                    <input
                      type="checkbox"
                      checked={kmSaveDist}
                      onChange={(e) => setKmSaveDist(e.target.checked)}
                    />
                    <span>Save distance (QCL_2)</span>
                  </label>
                </div>
              </div>
            ) : (
              <div className="space-y-2">
                <div className="grid grid-cols-3 gap-2">
                  <label className="flex flex-col gap-1">
                    <span>Cluster Method:</span>
                    <select
                      value={hLinkage}
                      onChange={(e) => setHLinkage(e.target.value)}
                      className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                    >
                      <option value="between_groups">Between-groups linkage</option>
                      <option value="within_groups">Within-groups linkage</option>
                      <option value="nearest_neighbor">Nearest neighbor</option>
                      <option value="furthest_neighbor">Furthest neighbor</option>
                      <option value="centroid">Centroid clustering</option>
                      <option value="median">Median clustering</option>
                      <option value="ward">Ward&apos;s method</option>
                    </select>
                  </label>
                  <label className="flex flex-col gap-1">
                    <span>Distance Measure:</span>
                    <select
                      value={hDistance}
                      onChange={(e) => setHDistance(e.target.value)}
                      className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                    >
                      <option value="squared_euclidean">Squared Euclidean</option>
                      <option value="euclidean">Euclidean</option>
                      <option value="manhattan">Manhattan (Block)</option>
                      <option value="chebychev">Chebychev</option>
                      <option value="minkowski">Minkowski</option>
                      <option value="cosine">Cosine</option>
                      <option value="pearson_correlation">Pearson Correlation</option>
                    </select>
                  </label>
                  <label className="flex flex-col gap-1">
                    <span>Standardize:</span>
                    <select
                      value={hStd}
                      onChange={(e) => setHStd(e.target.value)}
                      className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                    >
                      <option value="none">None</option>
                      <option value="zscore">Z scores</option>
                      <option value="range_neg1_to_1">Range -1 to 1</option>
                      <option value="range_0_to_1">Range 0 to 1</option>
                    </select>
                  </label>
                </div>
                <div className="flex items-center gap-3">
                  <label className="flex items-center gap-1.5">
                    <input
                      type="checkbox"
                      checked={saveCluster}
                      onChange={(e) => setSaveCluster(e.target.checked)}
                    />
                    <span>Save cluster solution (CLUk_1), k =</span>
                  </label>
                  <input
                    type="number"
                    min={2}
                    max={30}
                    disabled={!saveCluster}
                    value={hSaveK}
                    onChange={(e) => setHSaveK(Number(e.target.value))}
                    className="w-14 border border-slate-300 dark:border-slate-600 rounded px-1 py-0.5 bg-white dark:bg-slate-800"
                  />
                </div>
              </div>
            )}
          </>
        )}
      </div>
    </SpssDialogShell>
  );
};
