import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type {
  ProportionFormula,
  RankDirection,
  RankScoreType,
  TieMethod,
} from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";

export const RankCasesDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const [vars, setVars] = useState<string[]>([]);
  const [byVars, setByVars] = useState<string[]>([]);
  const [direction, setDirection] = useState<RankDirection>("smallest_to_largest");
  const [ties, setTies] = useState<TieMethod>("mean");
  const [formula, setFormula] = useState<ProportionFormula>("blom");

  const [wantRank, setWantRank] = useState(true);
  const [wantSavage, setWantSavage] = useState(false);
  const [wantFrac, setWantFrac] = useState(false);
  const [wantFracPct, setWantFracPct] = useState(false);
  const [wantSumW, setWantSumW] = useState(false);
  const [wantNtiles, setWantNtiles] = useState(false);
  const [ntilesGroups, setNtilesGroups] = useState(4);
  const [wantProp, setWantProp] = useState(false);
  const [wantNormal, setWantNormal] = useState(false);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleOk = async () => {
    setError(null);
    const scoreTypes: RankScoreType[] = [];
    if (wantRank) scoreTypes.push({ kind: "rank" });
    if (wantSavage) scoreTypes.push({ kind: "savage" });
    if (wantFrac) scoreTypes.push({ kind: "fractional_rank" });
    if (wantFracPct) scoreTypes.push({ kind: "fractional_rank_percent" });
    if (wantSumW) scoreTypes.push({ kind: "sum_of_case_weights" });
    if (wantNtiles) scoreTypes.push({ kind: "ntiles", groups: Math.max(2, ntilesGroups) });
    if (wantProp) scoreTypes.push({ kind: "proportion_estimate", formula });
    if (wantNormal) scoreTypes.push({ kind: "normal_scores", formula });

    if (scoreTypes.length === 0) {
      setError("Centang minimal 1 jenis Rank Score.");
      return;
    }

    setBusy(true);
    try {
      const resp = await tauriApi.transformRankCases({
        variables: vars,
        by_variables: byVars,
        direction,
        ties,
        score_types: scoreTypes,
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
      title="Rank Cases"
      open={activeDialog === "rank_cases"}
      onClose={closeDialog}
      onOk={handleOk}
      buildPasteRequest={() => {
        if (vars.length === 0) return null;
        const scoreTypes: RankScoreType[] = [];
        if (wantRank) scoreTypes.push({ kind: "rank" });
        if (wantSavage) scoreTypes.push({ kind: "savage" });
        if (wantFrac) scoreTypes.push({ kind: "fractional_rank" });
        if (wantFracPct) scoreTypes.push({ kind: "fractional_rank_percent" });
        if (wantSumW) scoreTypes.push({ kind: "sum_of_case_weights" });
        if (wantNtiles) scoreTypes.push({ kind: "ntiles", groups: Math.max(2, ntilesGroups) });
        if (wantProp) scoreTypes.push({ kind: "proportion_estimate", formula });
        if (wantNormal) scoreTypes.push({ kind: "normal_scores", formula });
        if (scoreTypes.length === 0) return null;
        return {
          operation: "rank_cases",
          config: {
            variables: vars,
            by_variables: byVars,
            direction,
            ties,
            score_types: scoreTypes,
          },
        };
      }}
      onReset={() => {
        setVars([]);
        setByVars([]);
        setWantRank(true);
        setWantSavage(false);
        setWantFrac(false);
        setWantFracPct(false);
        setWantSumW(false);
        setWantNtiles(false);
        setWantProp(false);
        setWantNormal(false);
        setError(null);
      }}
      busy={busy}
      error={error}
      okDisabled={vars.length === 0}
      maxWidthClass="max-w-[700px]"
    >
      <div className="space-y-3">
        <VariableTransferList
          variables={variableList}
          sourceHeightClass="h-44"
          buckets={[
            {
              id: "rank_vars",
              label: "Variable(s) (Numeric):",
              mode: "multiple",
              filter: "numeric",
              selected: vars,
              onChange: setVars,
              heightClass: "h-24",
            },
            {
              id: "by_vars",
              label: "By (Grouping Variables):",
              mode: "multiple",
              selected: byVars,
              onChange: setByVars,
              heightClass: "h-16",
            },
          ]}
        />

        <div className="grid grid-cols-2 gap-3 rounded-sm border p-2.5" style={{ borderColor: "var(--snv-border)" }}>
          <div className="space-y-1.5">
            <div className="text-[12.5px] font-semibold">Rank Types</div>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={wantRank} onChange={(e) => setWantRank(e.target.checked)} />
              <span>Rank</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={wantSavage} onChange={(e) => setWantSavage(e.target.checked)} />
              <span>Savage score</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={wantFrac} onChange={(e) => setWantFrac(e.target.checked)} />
              <span>Fractional rank</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={wantFracPct} onChange={(e) => setWantFracPct(e.target.checked)} />
              <span>Fractional rank as %</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={wantSumW} onChange={(e) => setWantSumW(e.target.checked)} />
              <span>Sum of case weights</span>
            </label>
            <div className="flex items-center gap-2">
              <label className="flex items-center gap-1.5">
                <input type="checkbox" checked={wantNtiles} onChange={(e) => setWantNtiles(e.target.checked)} />
                <span>Ntiles:</span>
              </label>
              <input
                type="number"
                min={2}
                max={100}
                disabled={!wantNtiles}
                value={ntilesGroups}
                onChange={(e) => setNtilesGroups(Number(e.target.value))}
                className="h-6 w-16 rounded-sm border px-1.5 disabled:opacity-45"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
            </div>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={wantProp} onChange={(e) => setWantProp(e.target.checked)} />
              <span>Proportion estimates</span>
            </label>
            <label className="flex items-center gap-1.5">
              <input type="checkbox" checked={wantNormal} onChange={(e) => setWantNormal(e.target.checked)} />
              <span>Normal scores</span>
            </label>
          </div>

          <div className="space-y-2.5">
            <div>
              <div className="mb-1 text-[12.5px] font-semibold">Assign Rank 1 to:</div>
              <label className="flex items-center gap-1.5">
                <input
                  type="radio"
                  checked={direction === "smallest_to_largest"}
                  onChange={() => setDirection("smallest_to_largest")}
                />
                <span>Smallest value</span>
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="radio"
                  checked={direction === "largest_to_smallest"}
                  onChange={() => setDirection("largest_to_smallest")}
                />
                <span>Largest value</span>
              </label>
            </div>

            <label className="flex flex-col gap-1">
              <span className="text-[12.5px] font-semibold">Rank Assigned to Ties:</span>
              <select
                value={ties}
                onChange={(e) => setTies(e.target.value as TieMethod)}
                className="h-7 rounded-sm border px-2"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              >
                <option value="mean">Mean</option>
                <option value="low">Low</option>
                <option value="high">High</option>
                <option value="sequential">Sequential ranks to unique values</option>
              </select>
            </label>

            <label className="flex flex-col gap-1">
              <span className="text-[12.5px] font-semibold">Proportion Estimation Formula:</span>
              <select
                value={formula}
                onChange={(e) => setFormula(e.target.value as ProportionFormula)}
                className="h-7 rounded-sm border px-2"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              >
                <option value="blom">Blom</option>
                <option value="tukey">Tukey</option>
                <option value="rankit">Rankit</option>
                <option value="van_der_waerden">Van der Waerden</option>
              </select>
            </label>
          </div>
        </div>
      </div>
    </SpssDialogShell>
  );
};
