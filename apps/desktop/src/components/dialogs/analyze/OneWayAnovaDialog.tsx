import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

const EQUAL_VAR_POSTHOC = [
  ["tukey", "Tukey HSD"],
  ["bonferroni", "Bonferroni"],
  ["sidak", "Sidak"],
  ["scheffe", "Scheffe"],
  ["lsd", "LSD"],
  ["gabriel", "Gabriel"],
  ["hochberg", "Hochberg's GT2"],
  ["snk", "S-N-K"],
  ["duncan", "Duncan"],
  ["dunnett", "Dunnett"],
] as const;

const UNEQUAL_VAR_POSTHOC = [
  ["games_howell", "Games-Howell"],
  ["tamhane", "Tamhane's T2"],
  ["dunnett_t3", "Dunnett's T3"],
  ["dunnett_c", "Dunnett's C"],
] as const;

export const OneWayAnovaDialog: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "analyze_oneway_anova");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [dependents, setDependents] = useState<string[]>([]);
  const [factor, setFactor] = useState<string[]>([]);
  const [descriptives, setDescriptives] = useState(true);
  const [homogeneity, setHomogeneity] = useState(true);
  const [welch, setWelch] = useState(true);
  const [brownForsythe, setBrownForsythe] = useState(false);
  const [effectSizes, setEffectSizes] = useState(true);
  const [meansPlot, setMeansPlot] = useState(false);
  const [postHoc, setPostHoc] = useState<string[]>(["tukey"]);
  const [dunnettControl, setDunnettControl] = useState<"last" | "first">("last");
  const [contrastText, setContrastText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const togglePostHoc = (id: string) => {
    setPostHoc((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]));
  };

  const canRun = dependents.length > 0 && factor.length > 0;

  const buildParams = (): ProcedureParams => {
    const contrasts = contrastText
      .split("\n")
      .map((s) => s.trim())
      .filter((s) => s.length > 0);
    return buildProcParams({
      dependent_vars: dependents,
      factor_var: factor[0],
      descriptives,
      homogeneity,
      welch,
      brown_forsythe: brownForsythe,
      effect_sizes: effectSizes,
      means_plot: meansPlot,
      post_hoc: postHoc.length > 0 ? postHoc : undefined,
      dunnett_control: dunnettControl,
      contrasts: contrasts.length > 0 ? contrasts : undefined,
    });
  };

  const handleReset = () => {
    setDependents([]);
    setFactor([]);
    setDescriptives(true);
    setHomogeneity(true);
    setWelch(true);
    setBrownForsythe(false);
    setEffectSizes(true);
    setMeansPlot(false);
    setPostHoc(["tukey"]);
    setDunnettControl("last");
    setContrastText("");
    setError(null);
  };

  const handleOk = async () => {
    if (!canRun) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure("base.oneway_anova", buildParams());
      pushToast("One-Way ANOVA selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <SpssDialogShell
      title="One-Way ANOVA"
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      onReset={handleReset}
      okDisabled={!canRun}
      busy={busy}
      error={error}
      maxWidthClass="max-w-[780px]"
      buildProcedurePaste={() =>
        canRun ? { procedureId: "base.oneway_anova", params: buildParams() } : null
      }
      helpText="ANOVA Satu Arah lengkap dengan Levene, Welch, Brown-Forsythe, Effect Sizes (Eta², Epsilon², Omega²), Contrasts, dan 14 metode Post-Hoc."
    >
      <div className="flex flex-col gap-3">
        <VariableTransferList
          variables={variables}
          sourceHeightClass="h-44"
          buckets={[
            {
              id: "deps",
              label: "Dependent List (Numeric):",
              mode: "multiple",
              filter: "numeric",
              selected: dependents,
              onChange: setDependents,
              heightClass: "h-24",
            },
            {
              id: "factor",
              label: "Factor:",
              mode: "single",
              filter: "all",
              selected: factor,
              onChange: setFactor,
            },
          ]}
        />

        <div
          className="grid grid-cols-3 gap-3 rounded-sm border p-2.5"
          style={{ borderColor: "var(--snv-border)" }}
        >
          <div className="flex flex-col gap-1">
            <span className="text-[12.5px] font-semibold">Options & Robust Tests</span>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={descriptives}
                onChange={(e) => setDescriptives(e.target.checked)}
              />
              <span>Descriptives</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={homogeneity}
                onChange={(e) => setHomogeneity(e.target.checked)}
              />
              <span>Homogeneity of variance (Levene)</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={welch}
                onChange={(e) => setWelch(e.target.checked)}
              />
              <span>Welch</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={brownForsythe}
                onChange={(e) => setBrownForsythe(e.target.checked)}
              />
              <span>Brown-Forsythe</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={effectSizes}
                onChange={(e) => setEffectSizes(e.target.checked)}
              />
              <span>Effect Sizes (Eta², Epsilon², Omega²)</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={meansPlot}
                onChange={(e) => setMeansPlot(e.target.checked)}
              />
              <span>Means plot</span>
            </label>
          </div>

          <div className="flex flex-col gap-1">
            <span className="text-[12.5px] font-semibold">Post Hoc — Equal Variances Assumed (10)</span>
            <div className="grid grid-cols-2 gap-1">
              {EQUAL_VAR_POSTHOC.map(([id, lbl]) => (
                <label key={id} className="flex items-center gap-1 text-[12.5px]">
                  <input
                    type="checkbox"
                    checked={postHoc.includes(id)}
                    onChange={() => togglePostHoc(id)}
                  />
                  <span>{lbl}</span>
                </label>
              ))}
            </div>
            {postHoc.includes("dunnett") && (
              <div className="mt-1 flex items-center gap-2 text-[12.5px]">
                <span>Dunnett Control:</span>
                <select
                  value={dunnettControl}
                  onChange={(e) => setDunnettControl(e.target.value as "last" | "first")}
                  className="h-5 rounded-sm border px-1"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                >
                  <option value="last">Last</option>
                  <option value="first">First</option>
                </select>
              </div>
            )}
          </div>

          <div className="flex flex-col gap-1">
            <span className="text-[12.5px] font-semibold">Equal Variances Not Assumed (4)</span>
            {UNEQUAL_VAR_POSTHOC.map(([id, lbl]) => (
              <label key={id} className="flex items-center gap-1.5 text-[12.5px]">
                <input
                  type="checkbox"
                  checked={postHoc.includes(id)}
                  onChange={() => togglePostHoc(id)}
                />
                <span>{lbl}</span>
              </label>
            ))}
            <label className="mt-1.5 flex flex-col gap-0.5 text-[12.5px]">
              <span className="font-semibold">Contrasts (1 baris/kontras):</span>
              <textarea
                rows={2}
                value={contrastText}
                onChange={(e) => setContrastText(e.target.value)}
                placeholder="1,-1,0"
                className="rounded-sm border p-1 font-mono text-[12.5px]"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                }}
              />
            </label>
          </div>
        </div>
      </div>
    </SpssDialogShell>
  );
};
