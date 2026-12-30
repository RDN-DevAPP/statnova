import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

type GeoTab = "moran" | "gwr" | "stp";

export const GeospatialDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_geospatial");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [tab, setTab] = useState<GeoTab>("moran");
  const [geojson, setGeojson] = useState("");
  const [idVar, setIdVar] = useState("");
  const [xVar, setXVar] = useState("");
  const [yVar, setYVar] = useState("");

  // Moran
  const [variable, setVariable] = useState("");
  const [weightsType, setWeightsType] = useState("queen");
  const [kNeighbors, setKNeighbors] = useState(4);
  const [saveLisa, setSaveLisa] = useState(true);

  // GWR
  const [depVar, setDepVar] = useState("");
  const [indepVars, setIndepVars] = useState<string[]>([]);
  const [kernel, setKernel] = useState("gaussian");
  const [bandwidth, setBandwidth] = useState("");
  const [saveCoefs, setSaveCoefs] = useState(false);

  // STP
  const [targetVar, setTargetVar] = useState("");
  const [timeVar, setTimeVar] = useState("");
  const [variogramModel, setVariogramModel] = useState("exponential");
  const [arOrder, setArOrder] = useState(1);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const numVars = variables.filter((v) => v.var_type.kind === "numeric");
  const hasLocation = Boolean((geojson.trim() && idVar) || (xVar && yVar));

  const procId =
    tab === "moran"
      ? "addons.spatial_moran"
      : tab === "gwr"
        ? "addons.spatial_gwr"
        : "addons.spatiotemporal";

  const canRun =
    hasLocation &&
    (tab === "moran"
      ? Boolean(variable)
      : tab === "gwr"
        ? Boolean(depVar && indepVars.length > 0)
        : Boolean(targetVar));

  const buildParams = (): ProcedureParams => {
    const loc: Record<string, unknown> = {
      ...(geojson.trim() ? { geojson: geojson.trim() } : {}),
      ...(idVar ? { id_var: idVar } : {}),
      ...(xVar ? { x_var: xVar } : {}),
      ...(yVar ? { y_var: yVar } : {}),
    };
    if (tab === "moran") {
      return buildProcParams({
        ...loc,
        variable,
        weights_type: weightsType,
        k_neighbors: kNeighbors,
        save_lisa: saveLisa,
      });
    }
    if (tab === "gwr") {
      return buildProcParams({
        ...loc,
        dependent_var: depVar,
        independent_vars: indepVars,
        kernel,
        ...(bandwidth.trim() ? { bandwidth: Number(bandwidth) } : {}),
        save_coefs: saveCoefs,
      });
    }
    return buildProcParams({
      ...loc,
      target_var: targetVar,
      ...(timeVar ? { time_var: timeVar } : {}),
      variogram_model: variogramModel,
      ar_order: arOrder,
    });
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(procId, buildParams());
      pushToast("Spatial / Temporal Modeling selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Spatial and Temporal Modeling"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={() => {
        setGeojson("");
        setIdVar("");
        setXVar("");
        setYVar("");
        setVariable("");
        setDepVar("");
        setIndepVars([]);
        setTargetVar("");
        setTimeVar("");
        setError(null);
      }}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() => (canRun ? { procedureId: procId, params: buildParams() } : null)}
      helpText="Analisis spasial 100% Pure Rust: Global Moran's I & LISA (Queen/Rook/IDW/KNN), Geographically Weighted Regression (GWR), dan Spatiotemporal Prediction (STP)."
    >
      <div className="space-y-3 text-xs">
        <div className="flex gap-1 border-b border-slate-200 dark:border-slate-700 pb-2">
          {(
            [
              ["moran", "Spatial Association (Moran's I / LISA)"],
              ["gwr", "Spatial GWR"],
              ["stp", "Spatiotemporal (STP)"],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              onClick={() => setTab(id)}
              className={`px-2.5 py-1 rounded text-xs font-medium ${
                tab === id
                  ? "bg-blue-600 text-white"
                  : "bg-slate-100 dark:bg-slate-800 text-slate-700 dark:text-slate-300"
              }`}
            >
              {label}
            </button>
          ))}
        </div>

        <div className="grid grid-cols-3 gap-2">
          <label className="flex flex-col gap-1">
            <span>GeoJSON Join ID Var:</span>
            <select
              value={idVar}
              onChange={(e) => setIdVar(e.target.value)}
              className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="">-- Optional --</option>
              {variables.map((v) => (
                <option key={v.name} value={v.name}>
                  {v.name}
                </option>
              ))}
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span>X / Longitude Var:</span>
            <select
              value={xVar}
              onChange={(e) => setXVar(e.target.value)}
              className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="">-- Optional --</option>
              {numVars.map((v) => (
                <option key={v.name} value={v.name}>
                  {v.name}
                </option>
              ))}
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span>Y / Latitude Var:</span>
            <select
              value={yVar}
              onChange={(e) => setYVar(e.target.value)}
              className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
            >
              <option value="">-- Optional --</option>
              {numVars.map((v) => (
                <option key={v.name} value={v.name}>
                  {v.name}
                </option>
              ))}
            </select>
          </label>
        </div>

        <label className="flex flex-col gap-1">
          <span>GeoJSON FeatureCollection (optional if X/Y selected):</span>
          <textarea
            rows={3}
            value={geojson}
            onChange={(e) => setGeojson(e.target.value)}
            placeholder='{"type":"FeatureCollection","features":[...]}'
            className="font-mono text-[12.5px] border rounded p-1.5 bg-white dark:bg-slate-800"
          />
        </label>

        {tab === "moran" && (
          <div className="space-y-2">
            <div className="grid grid-cols-3 gap-2">
              <label className="flex flex-col gap-1">
                <span>Target Variable:</span>
                <select
                  value={variable}
                  onChange={(e) => setVariable(e.target.value)}
                  className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="">-- Select --</option>
                  {numVars.map((v) => (
                    <option key={v.name} value={v.name}>
                      {v.name}
                    </option>
                  ))}
                </select>
              </label>
              <label className="flex flex-col gap-1">
                <span>Spatial Weights:</span>
                <select
                  value={weightsType}
                  onChange={(e) => setWeightsType(e.target.value)}
                  className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="queen">Queen Contiguity</option>
                  <option value="rook">Rook Contiguity</option>
                  <option value="idw">Inverse Distance (IDW)</option>
                  <option value="knn">K-Nearest Neighbors</option>
                </select>
              </label>
              <label className="flex flex-col gap-1">
                <span>K (for KNN):</span>
                <input
                  type="number"
                  min={1}
                  max={50}
                  value={kNeighbors}
                  onChange={(e) => setKNeighbors(Number(e.target.value) || 4)}
                  className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                />
              </label>
            </div>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={saveLisa}
                onChange={(e) => setSaveLisa(e.target.checked)}
              />
              <span>Save LISA_I and LISA_Cluster columns</span>
            </label>
          </div>
        )}

        {tab === "gwr" && (
          <div className="space-y-2">
            <div className="grid grid-cols-3 gap-2">
              <label className="flex flex-col gap-1">
                <span>Dependent Variable:</span>
                <select
                  value={depVar}
                  onChange={(e) => setDepVar(e.target.value)}
                  className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="">-- Select --</option>
                  {numVars.map((v) => (
                    <option key={v.name} value={v.name}>
                      {v.name}
                    </option>
                  ))}
                </select>
              </label>
              <label className="flex flex-col gap-1">
                <span>Kernel:</span>
                <select
                  value={kernel}
                  onChange={(e) => setKernel(e.target.value)}
                  className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="gaussian">Gaussian</option>
                  <option value="bisquare">Bisquare</option>
                </select>
              </label>
              <label className="flex flex-col gap-1">
                <span>Bandwidth (blank = Auto AICc):</span>
                <input
                  type="text"
                  value={bandwidth}
                  onChange={(e) => setBandwidth(e.target.value)}
                  placeholder="Auto"
                  className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                />
              </label>
            </div>
            <VariableTransferList
              variables={numVars.filter((v) => v.name !== depVar)}
              buckets={[
                {
                  id: "indep_vars",
                  label: "Independent Variables",
                  mode: "multiple",
                  selected: indepVars,
                  onChange: setIndepVars,
                },
              ]}
            />
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={saveCoefs}
                onChange={(e) => setSaveCoefs(e.target.checked)}
              />
              <span>Save local GWR coefficient columns</span>
            </label>
          </div>
        )}

        {tab === "stp" && (
          <div className="grid grid-cols-2 gap-2">
            <label className="flex flex-col gap-1">
              <span>Target Variable:</span>
              <select
                value={targetVar}
                onChange={(e) => setTargetVar(e.target.value)}
                className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
              >
                <option value="">-- Select --</option>
                {numVars.map((v) => (
                  <option key={v.name} value={v.name}>
                    {v.name}
                  </option>
                ))}
              </select>
            </label>
            <label className="flex flex-col gap-1">
              <span>Time Index Variable (optional):</span>
              <select
                value={timeVar}
                onChange={(e) => setTimeVar(e.target.value)}
                className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
              >
                <option value="">-- Row Order --</option>
                {variables.map((v) => (
                  <option key={v.name} value={v.name}>
                    {v.name}
                  </option>
                ))}
              </select>
            </label>
            <label className="flex flex-col gap-1">
              <span>Variogram Model:</span>
              <select
                value={variogramModel}
                onChange={(e) => setVariogramModel(e.target.value)}
                className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
              >
                <option value="exponential">Exponential</option>
                <option value="gaussian">Gaussian</option>
              </select>
            </label>
            <label className="flex flex-col gap-1">
              <span>AR Order:</span>
              <input
                type="number"
                min={1}
                max={6}
                value={arOrder}
                onChange={(e) => setArOrder(Number(e.target.value) || 1)}
                className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
              />
            </label>
          </div>
        )}
      </div>
    </SpssDialogShell>
  );
};
