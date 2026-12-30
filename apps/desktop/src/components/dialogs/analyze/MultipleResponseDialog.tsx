import React, { useEffect, useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type { MultipleResponseSet, ProcedureParams } from "../../../types/ipc";
import { SpssDialogShell } from "../shared/SpssDialogShell";
import { VariableTransferList } from "../shared/VariableTransferList";
import { buildProcParams } from "./FrequenciesDialog";

export const MultipleResponseDialog: React.FC = () => {
  const activeDialog = useAppStore((s) => s.activeDialog);
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const isDefine = activeDialog === "analyze_mr_define";
  const isFreq = activeDialog === "analyze_mr_frequencies";
  const isCross = activeDialog === "analyze_mr_crosstabs";
  const open = isDefine || isFreq || isCross;

  const [mrSets, setMrSets] = useState<MultipleResponseSet[]>([]);

  // Define MR set state
  const [setVars, setSetVars] = useState<string[]>([]);
  const [setName, setSetName] = useState("");
  const [setLabel, setSetLabel] = useState("");
  const [setKind, setSetKind] = useState<"dichotomy" | "category">("dichotomy");
  const [countedVal, setCountedVal] = useState("1");
  const [catMin, setCatMin] = useState("");
  const [catMax, setCatMax] = useState("");

  // Frequencies state
  const [selectedSets, setSelectedSets] = useState<string[]>([]);

  // Crosstabs state
  const [rowRef, setRowRef] = useState("");
  const [colRef, setColRef] = useState("");
  const [showRowPct, setShowRowPct] = useState(true);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    void (async () => {
      try {
        const list = await tauriApi.listMultipleResponseSets();
        setMrSets(list);
      } catch {
        setMrSets([]);
      }
    })();
  }, [open]);

  const handleSaveSet = async () => {
    const clean = setName.trim().startsWith("$") ? setName.trim() : `$${setName.trim()}`;
    if (clean.length < 2 || setVars.length < 2) {
      setError("Nama set (misal $media) dan minimal 2 variabel wajib diisi.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const firstVar = variables.find((v) => v.name === setVars[0]);
      const isNumeric = firstVar ? firstVar.var_type.kind !== "string" : true;
      const setPayload: MultipleResponseSet = {
        name: clean,
        label: setLabel.trim() || null,
        variables: setVars,
        set_type:
          setKind === "dichotomy"
            ? {
                kind: "dichotomy",
                counted_value: isNumeric
                  ? { type: "numeric", value: parseFloat(countedVal) || 1 }
                  : { type: "string", value: countedVal.trim() || "1" },
              }
            : {
                kind: "category",
                min: catMin.trim() ? parseInt(catMin, 10) : null,
                max: catMax.trim() ? parseInt(catMax, 10) : null,
              },
      };
      const updated = await tauriApi.defineMultipleResponseSet(setPayload);
      setMrSets(updated);
      setSetName("");
      setSetLabel("");
      setSetVars([]);
      pushToast(`Multiple Response Set '${clean}' disimpan`, "info");
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const handleDeleteSet = async (name: string) => {
    setBusy(true);
    setError(null);
    try {
      const updated = await tauriApi.deleteMultipleResponseSet(name);
      setMrSets(updated);
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const buildReq = (): { procedureId: string; params: ProcedureParams } | null => {
    if (isFreq) {
      if (selectedSets.length === 0) return null;
      return {
        procedureId: "base.mr_frequencies",
        params: buildProcParams({ sets: selectedSets }),
      };
    }
    if (isCross) {
      if (!rowRef || !colRef) return null;
      return {
        procedureId: "base.mr_crosstabs",
        params: buildProcParams({
          row_ref: rowRef,
          col_ref: colRef,
          show_row_pct: showRowPct,
        }),
      };
    }
    return null;
  };

  const handleOk = async () => {
    if (isDefine) {
      if (setName.trim() && setVars.length >= 2) {
        await handleSaveSet();
      }
      closeDialog();
      return;
    }
    const req = buildReq();
    if (!req) return;
    setBusy(true);
    setError(null);
    try {
      await tauriApi.runStatisticalProcedure(req.procedureId, req.params);
      pushToast(isFreq ? "Multiple Response Frequencies selesai" : "Multiple Response Crosstabs selesai", "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const title = isDefine
    ? "Define Multiple Response Sets"
    : isFreq
      ? "Multiple Response Frequencies"
      : "Multiple Response Crosstabs";

  const allRefOptions = [
    ...mrSets.map((s) => ({ value: s.name, label: `${s.name} (MR Set)` })),
    ...variables.map((v) => ({ value: v.name, label: v.name })),
  ];

  return (
    <SpssDialogShell
      title={title}
      open={open}
      onClose={closeDialog}
      onOk={handleOk}
      okLabel={isDefine ? "Done" : "OK"}
      okDisabled={!isDefine && buildReq() === null}
      busy={busy}
      error={error}
      buildProcedurePaste={!isDefine ? buildReq : undefined}
      helpText="Kelola himpunan Multiple Response ($set) serta jalankan analisis Multiple Response Frequencies dan Crosstabs."
    >
      {isDefine && (
        <div className="flex flex-col gap-3">
          <VariableTransferList
            variables={variables}
            sourceHeightClass="h-40"
            buckets={[
              {
                id: "vars",
                label: "Variables in Set (min 2):",
                mode: "multiple",
                selected: setVars,
                onChange: setSetVars,
                heightClass: "h-36",
              },
            ]}
          />

          <div
            className="grid grid-cols-2 gap-2.5 rounded-sm border p-2.5"
            style={{ borderColor: "var(--snv-border)" }}
          >
            <div className="flex flex-col gap-1.5">
              <label className="flex flex-col gap-0.5 text-[12.5px]">
                <span className="font-semibold">Set Name (otomatis awalan $):</span>
                <input
                  type="text"
                  value={setName}
                  onChange={(e) => setSetName(e.target.value)}
                  placeholder="$media"
                  className="h-6 rounded-sm border px-1.5"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                />
              </label>
              <label className="flex flex-col gap-0.5 text-[12.5px]">
                <span>Set Label (Optional):</span>
                <input
                  type="text"
                  value={setLabel}
                  onChange={(e) => setSetLabel(e.target.value)}
                  placeholder="Media Sosial Digunakan"
                  className="h-6 rounded-sm border px-1.5"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                />
              </label>
            </div>

            <div className="flex flex-col gap-1.5">
              <span className="text-[12.5px] font-semibold">Variable Coding</span>
              <div className="flex items-center gap-3 text-[12.5px]">
                <label className="flex items-center gap-1">
                  <input
                    type="radio"
                    checked={setKind === "dichotomy"}
                    onChange={() => setSetKind("dichotomy")}
                  />
                  <span>Dichotomies</span>
                </label>
                <label className="flex items-center gap-1">
                  <input
                    type="radio"
                    checked={setKind === "category"}
                    onChange={() => setSetKind("category")}
                  />
                  <span>Categories</span>
                </label>
              </div>
              {setKind === "dichotomy" ? (
                <label className="flex items-center gap-2 text-[12.5px]">
                  <span>Counted value:</span>
                  <input
                    type="text"
                    value={countedVal}
                    onChange={(e) => setCountedVal(e.target.value)}
                    className="h-6 w-20 rounded-sm border px-1.5"
                    style={{
                      backgroundColor: "var(--snv-surface)",
                      borderColor: "var(--snv-border)",
                    }}
                  />
                </label>
              ) : (
                <div className="flex items-center gap-2 text-[12.5px]">
                  <span>Range:</span>
                  <input
                    type="number"
                    value={catMin}
                    onChange={(e) => setCatMin(e.target.value)}
                    placeholder="Min"
                    className="h-6 w-16 rounded-sm border px-1.5"
                    style={{
                      backgroundColor: "var(--snv-surface)",
                      borderColor: "var(--snv-border)",
                    }}
                  />
                  <span>to</span>
                  <input
                    type="number"
                    value={catMax}
                    onChange={(e) => setCatMax(e.target.value)}
                    placeholder="Max"
                    className="h-6 w-16 rounded-sm border px-1.5"
                    style={{
                      backgroundColor: "var(--snv-surface)",
                      borderColor: "var(--snv-border)",
                    }}
                  />
                </div>
              )}
              <button
                type="button"
                disabled={busy || setVars.length < 2 || !setName.trim()}
                onClick={() => void handleSaveSet()}
                className="mt-1 flex h-6 items-center justify-center gap-1 rounded-sm border px-2 text-[13px] font-medium hover:bg-[var(--snv-chrome-hover)] disabled:opacity-40"
                style={{ borderColor: "var(--snv-border)" }}
              >
                <Plus className="h-3.5 w-3.5" />
                <span>Add / Update Set</span>
              </button>
            </div>
          </div>

          <div
            className="rounded-sm border p-2"
            style={{
              backgroundColor: "var(--snv-surface-muted)",
              borderColor: "var(--snv-border)",
            }}
          >
            <div className="mb-1 text-[12.5px] font-semibold">
              Defined Multiple Response Sets ({mrSets.length}):
            </div>
            {mrSets.length === 0 ? (
              <div className="text-[12.5px] italic" style={{ color: "var(--snv-text-subtle)" }}>
                Belum ada set yang didefinisikan pada dataset aktif.
              </div>
            ) : (
              mrSets.map((s) => (
                <div
                  key={s.name}
                  className="flex items-center justify-between border-b py-1 text-[13px] last:border-b-0"
                  style={{ borderColor: "var(--snv-border)" }}
                >
                  <span>
                    <strong>{s.name}</strong> {s.label ? `(${s.label})` : ""} —{" "}
                    <span style={{ color: "var(--snv-text-muted)" }}>
                      [{s.variables.join(", ")}]
                    </span>
                  </span>
                  <button
                    type="button"
                    onClick={() => void handleDeleteSet(s.name)}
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

      {isFreq && (
        <div className="flex flex-col gap-2">
          <span className="text-[13px] font-semibold">
            Pilih Multiple Response Set untuk Frequencies:
          </span>
          {mrSets.length === 0 ? (
            <div
              className="rounded-sm border p-3 text-[13px]"
              style={{
                backgroundColor: "var(--snv-surface-muted)",
                borderColor: "var(--snv-border)",
              }}
            >
              Belum ada Multiple Response Set. Buka{" "}
              <strong>Data → Define Multiple Response Sets...</strong> terlebih dahulu.
            </div>
          ) : (
            <div
              className="flex flex-col gap-1 rounded-sm border p-2"
              style={{ borderColor: "var(--snv-border)" }}
            >
              {mrSets.map((s) => (
                <label key={s.name} className="flex items-center gap-2 py-0.5">
                  <input
                    type="checkbox"
                    checked={selectedSets.includes(s.name)}
                    onChange={(e) =>
                      setSelectedSets((prev) =>
                        e.target.checked
                          ? [...prev, s.name]
                          : prev.filter((x) => x !== s.name),
                      )
                    }
                  />
                  <span className="font-medium">{s.name}</span>
                  <span className="text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
                    {s.label ?? s.variables.join(", ")}
                  </span>
                </label>
              ))}
            </div>
          )}
        </div>
      )}

      {isCross && (
        <div className="flex flex-col gap-3">
          <div className="grid grid-cols-2 gap-3">
            <label className="flex flex-col gap-1 text-[13px]">
              <span className="font-semibold">Row(s) (MR Set atau Variabel):</span>
              <select
                value={rowRef}
                onChange={(e) => setRowRef(e.target.value)}
                className="h-7 rounded-sm border px-2"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                }}
              >
                <option value="">-- Pilih baris --</option>
                {allRefOptions.map((o) => (
                  <option key={o.value} value={o.value}>
                    {o.label}
                  </option>
                ))}
              </select>
            </label>
            <label className="flex flex-col gap-1 text-[13px]">
              <span className="font-semibold">Column(s) (MR Set atau Variabel):</span>
              <select
                value={colRef}
                onChange={(e) => setColRef(e.target.value)}
                className="h-7 rounded-sm border px-2"
                style={{
                  backgroundColor: "var(--snv-surface)",
                  borderColor: "var(--snv-border)",
                }}
              >
                <option value="">-- Pilih kolom --</option>
                {allRefOptions.map((o) => (
                  <option key={o.value} value={o.value}>
                    {o.label}
                  </option>
                ))}
              </select>
            </label>
          </div>
          <label className="flex items-center gap-1.5">
            <input
              type="checkbox"
              checked={showRowPct}
              onChange={(e) => setShowRowPct(e.target.checked)}
            />
            <span>Display Row Percentages (based on respondents)</span>
          </label>
        </div>
      )}
    </SpssDialogShell>
  );
};
