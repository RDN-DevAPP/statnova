import React, { useState } from "react";
import { FolderOpen } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { MergeJoinMode, SecondaryDatasetSource } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";

export const MergeFilesDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const openDialog = useAppStore((s) => s.openDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const activeDataset = useAppStore((s) => s.activeDataset);
  const openDatasets = useAppStore((s) => s.openDatasets);
  const variableList = useAppStore((s) => s.variableList);
  const applySnapshot = useAppStore((s) => s.applySnapshot);

  const isAddVars = activeDialog === "merge_add_vars";
  const open = activeDialog === "merge_add_cases" || isAddVars;
  const otherDatasets = openDatasets.filter((d) => d.id !== activeDataset?.id);

  const [sourceKind, setSourceKind] = useState<"open" | "file">("open");
  const [secondaryId, setSecondaryId] = useState("");
  const [externalPath, setExternalPath] = useState("");

  // Add Cases options
  const [includeUnpaired, setIncludeUnpaired] = useState(true);
  const [sourceIndicator, setSourceIndicator] = useState("source01");

  // Add Variables options
  const [joinMode, setJoinMode] = useState<MergeJoinMode>("many_to_one_secondary_table");
  const [keyVars, setKeyVars] = useState<string[]>([]);
  const [keepPrimary, setKeepPrimary] = useState(true);
  const [suffix, setSuffix] = useState("_2");

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const browseFile = async () => {
    const picked = await tauriApi.pickOpenDataFile();
    if (picked) {
      setSourceKind("file");
      setExternalPath(picked);
    }
  };

  const handleOk = async () => {
    setError(null);
    let secondary: SecondaryDatasetSource;
    if (sourceKind === "open") {
      const targetId = secondaryId || otherDatasets[0]?.id;
      if (!targetId) {
        setError("Pilih dataset terbuka kedua atau gunakan External File.");
        return;
      }
      secondary = { kind: "open_dataset", dataset_id: targetId };
    } else {
      if (!externalPath.trim()) {
        setError("Pilih file eksternal terlebih dahulu.");
        return;
      }
      secondary = { kind: "external_file", path: externalPath.trim() };
    }

    setBusy(true);
    try {
      const resp = isAddVars
        ? await tauriApi.dataMergeAddVariables(secondary, {
            mode: joinMode,
            key_variables: keyVars,
            keep_primary_on_conflict: keepPrimary,
            conflict_suffix: suffix.trim() || "_2",
            new_dataset_name: null,
          })
        : await tauriApi.dataMergeAddCases(secondary, {
            include_unpaired: includeUnpaired,
            source_indicator_var: sourceIndicator.trim() || null,
            new_dataset_name: null,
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
      title={isAddVars ? "Merge Files — Add Variables" : "Merge Files — Add Cases"}
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      buildPasteRequest={() => {
        const ref =
          sourceKind === "open"
            ? (otherDatasets.find((d) => d.id === (secondaryId || otherDatasets[0]?.id))?.name ??
              "DataSet2")
            : externalPath.trim() || "secondary.sav";
        return isAddVars
          ? {
              operation: "match_files",
              secondary_ref: ref,
              mode: joinMode,
              key_variables: keyVars,
            }
          : {
              operation: "add_files",
              secondary_ref: ref,
            };
      }}
      busy={busy}
      error={error}
      maxWidthClass="max-w-[680px]"
    >
      <div className="space-y-3">
        <div className="flex border-b" style={{ borderColor: "var(--snv-border)" }}>
          <button
            type="button"
            onClick={() => openDialog("merge_add_cases")}
            className="border-b-2 px-3 py-1 font-medium"
            style={{
              borderColor: !isAddVars ? "var(--snv-accent)" : "transparent",
              color: !isAddVars ? "var(--snv-accent)" : "var(--snv-text-muted)",
            }}
          >
            Add Cases (Append Rows)
          </button>
          <button
            type="button"
            onClick={() => openDialog("merge_add_vars")}
            className="border-b-2 px-3 py-1 font-medium"
            style={{
              borderColor: isAddVars ? "var(--snv-accent)" : "transparent",
              color: isAddVars ? "var(--snv-accent)" : "var(--snv-text-muted)",
            }}
          >
            Add Variables (Join Columns)
          </button>
        </div>

        {/* Secondary dataset source */}
        <div className="space-y-2 rounded-sm border p-2.5" style={{ borderColor: "var(--snv-border)" }}>
          <div className="text-[12.5px] font-semibold">Secondary Dataset Source</div>
          <div className="flex items-center gap-2">
            <label className="flex shrink-0 items-center gap-1.5">
              <input
                type="radio"
                checked={sourceKind === "open"}
                onChange={() => setSourceKind("open")}
              />
              <span>Open dataset:</span>
            </label>
            <select
              disabled={sourceKind !== "open" || otherDatasets.length === 0}
              value={secondaryId || otherDatasets[0]?.id || ""}
              onChange={(e) => setSecondaryId(e.target.value)}
              className="h-6 flex-1 rounded-sm border px-1.5 disabled:opacity-45"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            >
              {otherDatasets.length === 0 ? (
                <option value="">(Tidak ada dataset terbuka lain)</option>
              ) : (
                otherDatasets.map((d) => (
                  <option key={d.id} value={d.id}>
                    {d.name} ({d.row_count}×{d.var_count})
                  </option>
                ))
              )}
            </select>
          </div>
          <div className="flex items-center gap-2">
            <label className="flex shrink-0 items-center gap-1.5">
              <input
                type="radio"
                checked={sourceKind === "file"}
                onChange={() => setSourceKind("file")}
              />
              <span>External file:</span>
            </label>
            <input
              type="text"
              disabled={sourceKind !== "file"}
              value={externalPath}
              onChange={(e) => setExternalPath(e.target.value)}
              placeholder="Path file .sav/.csv/.xlsx/.snv..."
              className="h-6 flex-1 rounded-sm border px-2 disabled:opacity-45"
              style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
            />
            <button
              type="button"
              onClick={() => void browseFile()}
              className="flex h-6 items-center gap-1 rounded-sm border px-2 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <FolderOpen className="h-3.5 w-3.5" /> Browse...
            </button>
          </div>
        </div>

        {isAddVars ? (
          <div className="space-y-2.5">
            <label className="flex flex-col gap-1">
              <span className="text-[12.5px] font-semibold">Join Method (Match cases on key variables):</span>
              <select
                value={joinMode}
                onChange={(e) => setJoinMode(e.target.value as MergeJoinMode)}
                className="h-7 rounded-sm border px-2"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              >
                <option value="many_to_one_secondary_table">
                  Many-to-One (Secondary is keyed lookup table)
                </option>
                <option value="one_to_one">One-to-One merge based on key values</option>
                <option value="one_to_many_primary_table">
                  One-to-Many (Active dataset is keyed lookup table)
                </option>
                <option value="non_keyed">Non-keyed merge (match by case order)</option>
              </select>
            </label>

            {joinMode !== "non_keyed" && (
              <VariableTransferList
                variables={variableList}
                sourceHeightClass="h-32"
                buckets={[
                  {
                    id: "keys",
                    label: "Key Variables:",
                    mode: "multiple",
                    selected: keyVars,
                    onChange: setKeyVars,
                    heightClass: "h-24",
                  },
                ]}
              />
            )}

            <div className="flex items-center gap-4">
              <label className="flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={keepPrimary}
                  onChange={(e) => setKeepPrimary(e.target.checked)}
                />
                <span>Keep active dataset variable on name conflict</span>
              </label>
              {!keepPrimary && (
                <input
                  type="text"
                  value={suffix}
                  onChange={(e) => setSuffix(e.target.value)}
                  placeholder="Suffix (_2)"
                  className="h-6 w-20 rounded-sm border px-1.5"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
              )}
            </div>
          </div>
        ) : (
          <div className="space-y-2">
            <label className="flex cursor-pointer items-center gap-2">
              <input
                type="checkbox"
                checked={includeUnpaired}
                onChange={(e) => setIncludeUnpaired(e.target.checked)}
              />
              <span>Include unpaired variables (isi System-Missing pada dataset yang tidak memilikinya)</span>
            </label>
            <label className="flex items-center gap-2">
              <span className="text-[13px]" style={{ color: "var(--snv-text-muted)" }}>
                Indicate case source as variable (opsional):
              </span>
              <input
                type="text"
                value={sourceIndicator}
                onChange={(e) => setSourceIndicator(e.target.value)}
                className="h-6 w-40 rounded-sm border px-2"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
            </label>
          </div>
        )}
      </div>
    </SpssDialogShell>
  );
};
