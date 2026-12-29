import React, { useEffect, useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

type FcTab = "modeler" | "decompose" | "acf" | "spectral" | "tcm";

export const ForecastingDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const open =
    activeDialog === "analyze_ts_modeler" ||
    activeDialog === "analyze_ts_decompose" ||
    activeDialog === "analyze_ts_acf" ||
    activeDialog === "analyze_ts_ccf" ||
    activeDialog === "analyze_ts_spectral" ||
    activeDialog === "analyze_ts_tcm";
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [tab, setTab] = useState<FcTab>("modeler");
  const [singleVar, setSingleVar] = useState<string[]>([]);
  const [multiVars, setMultiVars] = useState<string[]>([]);
  const [method, setMethod] = useState("expert");
  const [esModel, setEsModel] = useState("winters_additive");
  const [pAr, setPAr] = useState(1);
  const [dDiff, setDDiff] = useState(0);
  const [qMa, setQMa] = useState(0);
  const [period, setPeriod] = useState(12);
  const [horizon, setHorizon] = useState(12);
  const [decompType, setDecompType] = useState("multiplicative");
  const [ccfMode, setCcfMode] = useState(false);
  const [maxLag, setMaxLag] = useState(16);
  const [window, setWindow] = useState("tukey_hamming");
  const [saveFit, setSaveFit] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (activeDialog === "analyze_ts_modeler") setTab("modeler");
    else if (activeDialog === "analyze_ts_decompose") setTab("decompose");
    else if (activeDialog === "analyze_ts_acf") {
      setTab("acf");
      setCcfMode(false);
    } else if (activeDialog === "analyze_ts_ccf") {
      setTab("acf");
      setCcfMode(true);
    } else if (activeDialog === "analyze_ts_spectral") setTab("spectral");
    else if (activeDialog === "analyze_ts_tcm") setTab("tcm");
  }, [activeDialog]);

  const procedureId =
    tab === "modeler"
      ? "addons.ts_modeler"
      : tab === "decompose"
        ? "addons.ts_decompose"
        : tab === "acf"
          ? "addons.ts_acf_pacf"
          : tab === "spectral"
            ? "addons.ts_spectral"
            : "addons.ts_tcm";

  const canRun =
    tab === "modeler" || tab === "decompose" || tab === "spectral"
      ? singleVar.length === 1
      : tab === "tcm" || (tab === "acf" && ccfMode)
        ? multiVars.length >= 2
        : multiVars.length >= 1;

  const buildParams = (): ProcedureParams => {
    if (tab === "modeler") {
      return buildProcParams(
        {
          dependent_var: singleVar[0],
          method,
          es_model: esModel,
          p: pAr,
          d: dDiff,
          q: qMa,
          seasonal_period: period,
          forecast_horizon: horizon,
          save_fitted: saveFit,
          save_residuals: saveFit,
          save_ci: saveFit,
        },
        new Set(["p", "d", "q", "seasonal_period", "forecast_horizon"]),
      );
    }
    if (tab === "decompose") {
      return buildProcParams(
        {
          variable: singleVar[0],
          period,
          model_type: decompType,
          save_components: saveFit,
        },
        new Set(["period"]),
      );
    }
    if (tab === "acf") {
      return buildProcParams(
        { variables: multiVars, max_lag: maxLag, diff: dDiff, ccf: ccfMode },
        new Set(["max_lag", "diff"]),
      );
    }
    if (tab === "spectral") {
      return buildProcParams({ variable: singleVar[0], window });
    }
    return buildProcParams({ variables: multiVars, max_lag: 4 }, new Set(["max_lag"]));
  };

  const handleReset = () => {
    setSingleVar([]);
    setMultiVars([]);
    setSaveFit(false);
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(procedureId, buildParams());
      pushToast("Forecasting / Time Series selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="Forecasting & Time Series"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      buildProcedurePaste={() => (canRun ? { procedureId, params: buildParams() } : null)}
      helpText="Expert Modeler / ARIMA / Exponential Smoothing, Seasonal Decomposition, ACF/PACF/CCF, Spectral Density, dan Temporal Causal Modeling."
    >
      <div className="space-y-3 text-xs">
        <div className="flex flex-wrap gap-1 border-b border-slate-200 dark:border-slate-700 pb-2">
          {(
            [
              ["modeler", "ARIMA / Expert"],
              ["decompose", "Seasonal Decomp"],
              ["acf", "ACF / PACF / CCF"],
              ["spectral", "Spectral"],
              ["tcm", "Temporal Causal (TCM)"],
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

        <VariableTransferList
          variables={variables}
          sourceFilter="numeric"
          buckets={[
            tab === "modeler" || tab === "decompose" || tab === "spectral"
              ? {
                  id: "single",
                  label: "Time Series Variable:",
                  mode: "single",
                  filter: "numeric",
                  selected: singleVar,
                  onChange: setSingleVar,
                  heightClass: "h-16",
                }
              : {
                  id: "multi",
                  label: tab === "tcm" ? "Series Variables (min. 2):" : "Series Variable(s):",
                  mode: "multiple",
                  filter: "numeric",
                  selected: multiVars,
                  onChange: setMultiVars,
                  heightClass: "h-28",
                },
          ]}
        />

        {tab === "modeler" && (
          <div className="space-y-2">
            <div className="grid grid-cols-2 gap-2">
              <label className="flex flex-col gap-1">
                <span>Method:</span>
                <select
                  value={method}
                  onChange={(e) => setMethod(e.target.value)}
                  className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="expert">Expert Modeler (Auto BIC)</option>
                  <option value="arima">ARIMA(p,d,q)</option>
                  <option value="exponential_smoothing">Exponential Smoothing</option>
                </select>
              </label>
              {method === "exponential_smoothing" && (
                <label className="flex flex-col gap-1">
                  <span>Smoothing Model:</span>
                  <select
                    value={esModel}
                    onChange={(e) => setEsModel(e.target.value)}
                    className="border border-slate-300 dark:border-slate-600 rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                  >
                    <option value="simple">Simple</option>
                    <option value="holt">Holt&apos;s Linear Trend</option>
                    <option value="brown">Brown&apos;s Linear Trend</option>
                    <option value="damped_trend">Damped Trend</option>
                    <option value="simple_seasonal">Simple Seasonal</option>
                    <option value="winters_additive">Winters&apos; Additive</option>
                    <option value="winters_multiplicative">Winters&apos; Multiplicative</option>
                  </select>
                </label>
              )}
            </div>
            <div className="flex flex-wrap items-center gap-3">
              {method === "arima" && (
                <>
                  <label className="flex items-center gap-1">
                    <span>p:</span>
                    <input type="number" min={0} max={6} value={pAr} onChange={(e) => setPAr(Number(e.target.value))} className="w-12 border rounded px-1 py-0.5 bg-white dark:bg-slate-800" />
                  </label>
                  <label className="flex items-center gap-1">
                    <span>d:</span>
                    <input type="number" min={0} max={2} value={dDiff} onChange={(e) => setDDiff(Number(e.target.value))} className="w-12 border rounded px-1 py-0.5 bg-white dark:bg-slate-800" />
                  </label>
                  <label className="flex items-center gap-1">
                    <span>q:</span>
                    <input type="number" min={0} max={6} value={qMa} onChange={(e) => setQMa(Number(e.target.value))} className="w-12 border rounded px-1 py-0.5 bg-white dark:bg-slate-800" />
                  </label>
                </>
              )}
              <label className="flex items-center gap-1">
                <span>Period:</span>
                <input type="number" min={1} max={52} value={period} onChange={(e) => setPeriod(Number(e.target.value))} className="w-14 border rounded px-1 py-0.5 bg-white dark:bg-slate-800" />
              </label>
              <label className="flex items-center gap-1">
                <span>Horizon:</span>
                <input type="number" min={1} max={100} value={horizon} onChange={(e) => setHorizon(Number(e.target.value))} className="w-14 border rounded px-1 py-0.5 bg-white dark:bg-slate-800" />
              </label>
              <label className="flex items-center gap-1">
                <input type="checkbox" checked={saveFit} onChange={(e) => setSaveFit(e.target.checked)} />
                <span>Save FIT/ERR/CI</span>
              </label>
            </div>
          </div>
        )}

        {tab === "decompose" && (
          <div className="flex flex-wrap items-center gap-4">
            <label className="flex items-center gap-1.5">
              <span>Model:</span>
              <select value={decompType} onChange={(e) => setDecompType(e.target.value)} className="border rounded px-1.5 py-0.5 bg-white dark:bg-slate-800">
                <option value="multiplicative">Multiplicative</option>
                <option value="additive">Additive</option>
              </select>
            </label>
            <label className="flex items-center gap-1.5">
              <span>Period:</span>
              <input type="number" min={2} max={52} value={period} onChange={(e) => setPeriod(Number(e.target.value))} className="w-14 border rounded px-1 py-0.5 bg-white dark:bg-slate-800" />
            </label>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={saveFit} onChange={(e) => setSaveFit(e.target.checked)} />
              <span>Save SAS/STC/ERR</span>
            </label>
          </div>
        )}

        {tab === "acf" && (
          <div className="flex flex-wrap items-center gap-4">
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={ccfMode} onChange={(e) => setCcfMode(e.target.checked)} />
              <span>Cross-Correlations (CCF)</span>
            </label>
            <label className="flex items-center gap-1.5">
              <span>Max Lag:</span>
              <input type="number" min={1} max={60} value={maxLag} onChange={(e) => setMaxLag(Number(e.target.value))} className="w-14 border rounded px-1 py-0.5 bg-white dark:bg-slate-800" />
            </label>
          </div>
        )}

        {tab === "spectral" && (
          <label className="flex items-center gap-2">
            <span>Spectral Window:</span>
            <select value={window} onChange={(e) => setWindow(e.target.value)} className="border rounded px-2 py-0.5 bg-white dark:bg-slate-800">
              <option value="tukey_hamming">Tukey-Hamming</option>
              <option value="parzen">Parzen</option>
              <option value="bartlett">Bartlett</option>
              <option value="daniell">Daniell</option>
            </select>
          </label>
        )}
      </div>
    </SpssDialogShell>
  );
};
