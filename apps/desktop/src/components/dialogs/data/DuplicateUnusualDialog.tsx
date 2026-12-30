import React, { useState } from "react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";

export const DuplicateUnusualDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const openDialog = useAppStore((s) => s.openDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const isUnusual = activeDialog === "unusual";
  const open = activeDialog === "duplicates" || isUnusual;

  // Duplicate cases
  const [matchVars, setMatchVars] = useState<string[]>([]);
  const [primaryVar, setPrimaryVar] = useState("PrimaryLast");
  const [primaryIsLast, setPrimaryIsLast] = useState(true);
  const [seqVar, setSeqVar] = useState("MatchSequence");
  const [includeSeq, setIncludeSeq] = useState(true);
  const [moveDupTop, setMoveDupTop] = useState(false);

  // Unusual cases
  const [unusualVars, setUnusualVars] = useState<string[]>([]);
  const [maxPeers, setMaxPeers] = useState(5);
  const [cutoff, setCutoff] = useState(2.0);
  const [useTopPct, setUseTopPct] = useState(false);
  const [topPct, setTopPct] = useState(5);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleOk = async () => {
    setError(null);
    setBusy(true);
    try {
      const resp = isUnusual
        ? await tauriApi.dataIdentifyUnusual({
            variables: unusualVars,
            max_peer_groups: Math.max(1, maxPeers),
            anomaly_cutoff: cutoff,
            top_percent: useTopPct ? topPct : null,
            seed: 42,
          })
        : await tauriApi.dataIdentifyDuplicates({
            match_variables: matchVars,
            sort_within_groups: [],
            primary_indicator_var: primaryVar.trim() || "PrimaryLast",
            primary_is_last: primaryIsLast,
            match_sequence_var: includeSeq ? seqVar.trim() || "MatchSequence" : null,
            move_duplicates_to_top: moveDupTop,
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
      title={isUnusual ? "Identify Unusual Cases" : "Identify Duplicate Cases"}
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      busy={busy}
      error={error}
      okDisabled={isUnusual ? unusualVars.length === 0 : matchVars.length === 0}
    >
      <div className="space-y-3">
        <div className="flex border-b" style={{ borderColor: "var(--snv-border)" }}>
          <button
            type="button"
            onClick={() => openDialog("duplicates")}
            className="border-b-2 px-3 py-1 font-medium"
            style={{
              borderColor: !isUnusual ? "var(--snv-accent)" : "transparent",
              color: !isUnusual ? "var(--snv-accent)" : "var(--snv-text-muted)",
            }}
          >
            Identify Duplicate Cases
          </button>
          <button
            type="button"
            onClick={() => openDialog("unusual")}
            className="border-b-2 px-3 py-1 font-medium"
            style={{
              borderColor: isUnusual ? "var(--snv-accent)" : "transparent",
              color: isUnusual ? "var(--snv-accent)" : "var(--snv-text-muted)",
            }}
          >
            Identify Unusual Cases (Anomaly)
          </button>
        </div>

        {isUnusual ? (
          <div className="space-y-3">
            <VariableTransferList
              variables={variableList}
              sourceHeightClass="h-40"
              buckets={[
                {
                  id: "unusual_vars",
                  label: "Analysis Variables:",
                  mode: "multiple",
                  selected: unusualVars,
                  onChange: setUnusualVars,
                  heightClass: "h-32",
                },
              ]}
            />
            <div className="grid grid-cols-3 gap-3">
              <label className="flex flex-col gap-1">
                <span className="text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
                  Max Peer Groups:
                </span>
                <input
                  type="number"
                  min={1}
                  max={20}
                  value={maxPeers}
                  onChange={(e) => setMaxPeers(Number(e.target.value))}
                  className="h-7 rounded-sm border px-2"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </label>
              <label className="flex flex-col gap-1">
                <span className="text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
                  Anomaly Index Cutoff:
                </span>
                <input
                  type="number"
                  step={0.1}
                  disabled={useTopPct}
                  value={cutoff}
                  onChange={(e) => setCutoff(Number(e.target.value))}
                  className="h-7 rounded-sm border px-2 disabled:opacity-45"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </label>
              <div className="flex flex-col gap-1">
                <label className="flex items-center gap-1.5 text-[12.5px]">
                  <input
                    type="checkbox"
                    checked={useTopPct}
                    onChange={(e) => setUseTopPct(e.target.checked)}
                  />
                  <span>Flag Top %:</span>
                </label>
                <input
                  type="number"
                  min={1}
                  max={50}
                  disabled={!useTopPct}
                  value={topPct}
                  onChange={(e) => setTopPct(Number(e.target.value))}
                  className="h-7 rounded-sm border px-2 disabled:opacity-45"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </div>
            </div>
          </div>
        ) : (
          <div className="space-y-3">
            <VariableTransferList
              variables={variableList}
              sourceHeightClass="h-40"
              buckets={[
                {
                  id: "dup_vars",
                  label: "Define matching cases by:",
                  mode: "multiple",
                  selected: matchVars,
                  onChange: setMatchVars,
                  heightClass: "h-32",
                },
              ]}
            />
            <div className="grid grid-cols-2 gap-3">
              <label className="flex flex-col gap-1">
                <span className="text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
                  Indicator of primary cases:
                </span>
                <input
                  type="text"
                  value={primaryVar}
                  onChange={(e) => setPrimaryVar(e.target.value)}
                  className="h-7 rounded-sm border px-2"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </label>
              <div className="flex flex-col gap-1">
                <label className="flex items-center gap-1.5 text-[12.5px]">
                  <input
                    type="checkbox"
                    checked={includeSeq}
                    onChange={(e) => setIncludeSeq(e.target.checked)}
                  />
                  <span>Sequential count variable:</span>
                </label>
                <input
                  type="text"
                  disabled={!includeSeq}
                  value={seqVar}
                  onChange={(e) => setSeqVar(e.target.value)}
                  className="h-7 rounded-sm border px-2 disabled:opacity-45"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              </div>
            </div>
            <div className="flex flex-wrap items-center gap-4">
              <label className="flex items-center gap-1.5">
                <input
                  type="radio"
                  checked={primaryIsLast}
                  onChange={() => setPrimaryIsLast(true)}
                />
                <span>Last case in each group is primary</span>
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="radio"
                  checked={!primaryIsLast}
                  onChange={() => setPrimaryIsLast(false)}
                />
                <span>First case is primary</span>
              </label>
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={moveDupTop}
                  onChange={(e) => setMoveDupTop(e.target.checked)}
                />
                <span>Move duplicate cases to top</span>
              </label>
            </div>
          </div>
        )}
      </div>
    </SpssDialogShell>
  );
};
