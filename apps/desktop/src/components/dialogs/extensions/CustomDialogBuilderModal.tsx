import React, { useState } from "react";
import { Plus, Trash2, Wrench, X } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../../lib/tauriApi";
import { useAppStore } from "../../../store/useAppStore";
import type {
  CustomControlKind,
  CustomControlSpec,
  CustomDialogExecutionMode,
  CustomDialogSpec,
} from "../../../types/ipc";

export const CustomDialogBuilderModal: React.FC = () => {
  const open = useAppStore((s) => s.activeDialog === "extensions_dialog_builder");
  const closeDialog = useAppStore((s) => s.closeDialog);
  const variables = useAppStore((s) => s.variableList);
  const pushToast = useAppStore((s) => s.pushToast);

  const [id, setId] = useState("custom_summary");
  const [title, setTitle] = useState("Custom Descriptive Summary");
  const [category, setCategory] = useState("Extensions");
  const [description, setDescription] = useState("Runs a reusable template over selected variables.");
  const [execMode, setExecMode] = useState<CustomDialogExecutionMode>("spss_syntax");
  const [template, setTemplate] = useState("DESCRIPTIVES VARIABLES={{vars}} /STATISTICS=MEAN STDDEV MIN MAX.");
  const [controls, setControls] = useState<CustomControlSpec[]>([
    { key: "vars", label: "Target Variables", kind: "var_multi", required: true },
  ]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (!open) return null;

  const addControl = () => {
    const idx = controls.length + 1;
    setControls((prev) => [
      ...prev,
      { key: `param${idx}`, label: `Parameter ${idx}`, kind: "text", required: false },
    ]);
  };

  const updateControl = (idx: number, patch: Partial<CustomControlSpec>) => {
    setControls((prev) => prev.map((c, i) => (i === idx ? { ...c, ...patch } : c)));
  };

  const handleSave = async () => {
    setBusy(true);
    setError(null);
    const spec: CustomDialogSpec = {
      id: id.trim().replace(/\s+/g, "_"),
      title: title.trim(),
      category: category.trim() || "Extensions",
      description: description.trim(),
      controls,
      execution_mode: execMode,
      template,
      enabled: true,
    };
    try {
      await tauriApi.saveCustomDialog(spec);
      pushToast(`Custom Dialog '${spec.title}' disimpan & dipasang di Extension Hub`, "info");
      closeDialog();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
      <div className="flex w-full max-w-5xl max-h-[90vh] flex-col rounded border border-slate-300 dark:border-slate-700 bg-white dark:bg-slate-900 text-slate-900 dark:text-slate-100 shadow-2xl overflow-hidden text-xs">
        <div className="flex items-center justify-between border-b border-slate-200 dark:border-slate-700 px-4 py-2.5 bg-slate-100 dark:bg-slate-800">
          <div className="flex items-center gap-2 font-semibold text-sm">
            <Wrench className="h-4 w-4 text-[var(--snv-accent-text)]" />
            <span>Custom Dialog Builder (.sncd.json)</span>
          </div>
          <button type="button" onClick={closeDialog} className="p-1 rounded hover:bg-slate-200 dark:hover:bg-slate-700">
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="grid grid-cols-12 gap-4 p-4 overflow-y-auto flex-1">
          <div className="col-span-7 space-y-3">
            <div className="grid grid-cols-2 gap-2">
              <label className="flex flex-col gap-1">
                <span className="font-medium">Dialog ID:</span>
                <input
                  type="text"
                  value={id}
                  onChange={(e) => setId(e.target.value)}
                  className="border rounded px-2 py-1 font-mono bg-white dark:bg-slate-800"
                />
              </label>
              <label className="flex flex-col gap-1">
                <span className="font-medium">Title:</span>
                <input
                  type="text"
                  value={title}
                  onChange={(e) => setTitle(e.target.value)}
                  className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
                />
              </label>
              <label className="flex flex-col gap-1">
                <span>Menu Category:</span>
                <input
                  type="text"
                  value={category}
                  onChange={(e) => setCategory(e.target.value)}
                  className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
                />
              </label>
              <label className="flex flex-col gap-1">
                <span>Execution Mode:</span>
                <select
                  value={execMode}
                  onChange={(e) => setExecMode(e.target.value as CustomDialogExecutionMode)}
                  className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="spss_syntax">SPSS Syntax (.sps)</option>
                  <option value="python3">Python 3 Script</option>
                  <option value="r">R Script</option>
                </select>
              </label>
              <label className="flex flex-col gap-1 col-span-2">
                <span>Description:</span>
                <input
                  type="text"
                  value={description}
                  onChange={(e) => setDescription(e.target.value)}
                  className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
                />
              </label>
            </div>

            <div className="space-y-1.5 border-t border-slate-200 dark:border-slate-700 pt-2">
              <div className="flex items-center justify-between">
                <span className="font-semibold">Controls (referenced via {"{{key}}"}):</span>
                <button
                  type="button"
                  onClick={addControl}
                  className="flex items-center gap-1 rounded border px-2 py-0.5 hover:bg-slate-100 dark:hover:bg-slate-800"
                >
                  <Plus className="h-3.5 w-3.5" />
                  <span>Add Control</span>
                </button>
              </div>
              {controls.map((ctrl, idx) => (
                <div
                  key={idx}
                  className="grid grid-cols-12 gap-1.5 items-center rounded border border-slate-200 dark:border-slate-700 p-1.5"
                >
                  <input
                    type="text"
                    value={ctrl.key}
                    onChange={(e) => updateControl(idx, { key: e.target.value })}
                    placeholder="key"
                    className="col-span-3 border rounded px-1.5 py-0.5 font-mono bg-white dark:bg-slate-800"
                  />
                  <input
                    type="text"
                    value={ctrl.label}
                    onChange={(e) => updateControl(idx, { label: e.target.value })}
                    placeholder="Label"
                    className="col-span-4 border rounded px-1.5 py-0.5 bg-white dark:bg-slate-800"
                  />
                  <select
                    value={ctrl.kind}
                    onChange={(e) => updateControl(idx, { kind: e.target.value as CustomControlKind })}
                    className="col-span-4 border rounded px-1 py-0.5 bg-white dark:bg-slate-800"
                  >
                    <option value="var_single">Single Variable</option>
                    <option value="var_multi">Multi Variables</option>
                    <option value="numeric">Numeric Input</option>
                    <option value="text">Text Input</option>
                    <option value="select">Select Dropdown</option>
                    <option value="checkbox">Checkbox</option>
                  </select>
                  <button
                    type="button"
                    onClick={() => setControls((prev) => prev.filter((_, i) => i !== idx))}
                    className="col-span-1 text-slate-500 dark:text-slate-300 hover:text-red-500 flex justify-center"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              ))}
            </div>

            <label className="flex flex-col gap-1">
              <span className="font-semibold">Template ({execMode}):</span>
              <textarea
                rows={4}
                value={template}
                onChange={(e) => setTemplate(e.target.value)}
                className="font-mono text-[12.5px] border rounded p-2 bg-white dark:bg-slate-800"
              />
            </label>
            {error && <div className="rounded border border-red-300 bg-red-50 p-2 text-red-800 dark:border-red-800 dark:bg-red-950/70 dark:text-red-200">{error}</div>}
          </div>

          {/* Right: Live Preview */}
          <div className="col-span-5 border-l border-slate-200 dark:border-slate-700 pl-4 space-y-3">
            <div className="font-semibold text-[12.5px] uppercase text-slate-600 dark:text-slate-300">Live Dialog Preview</div>
            <div className="rounded border border-slate-300 dark:border-slate-700 bg-slate-50 dark:bg-slate-950 p-3 space-y-2.5">
              <div className="font-semibold text-sm border-b border-slate-200 dark:border-slate-800 pb-1.5">
                {title || "(Untitled Dialog)"}
              </div>
              <div className="text-[12.5px] text-slate-600 dark:text-slate-300">{description}</div>
              {controls.map((c, idx) => (
                <div key={idx} className="flex flex-col gap-1">
                  <span className="font-medium">
                    {c.label} <span className="font-mono text-xs text-slate-500 dark:text-slate-300">{`{{${c.key}}}`}</span>
                  </span>
                  {c.kind === "checkbox" ? (
                    <label className="flex items-center gap-1.5">
                      <input type="checkbox" disabled />
                      <span>Enabled</span>
                    </label>
                  ) : c.kind === "var_single" || c.kind === "var_multi" ? (
                    <select disabled className="border rounded px-1.5 py-1 bg-white dark:bg-slate-900 text-slate-900 dark:text-slate-100 opacity-80">
                      <option>
                        {variables.length > 0 ? variables[0].name : "(Dataset Variables)"}
                      </option>
                    </select>
                  ) : (
                    <input
                      type={c.kind === "numeric" ? "number" : "text"}
                      disabled
                      placeholder={c.default_value ?? c.label}
                      className="border rounded px-2 py-1 bg-white dark:bg-slate-900 text-slate-900 dark:text-slate-100 opacity-80"
                    />
                  )}
                </div>
              ))}
            </div>
          </div>
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-slate-200 dark:border-slate-700 px-4 py-2.5 bg-slate-50 dark:bg-slate-800/70">
          <button
            type="button"
            onClick={closeDialog}
            className="rounded border border-slate-300 dark:border-slate-600 px-3 py-1 hover:bg-slate-100 dark:hover:bg-slate-700"
          >
            Cancel
          </button>
          <button
            type="button"
            disabled={busy || !id.trim() || !title.trim()}
            onClick={() => void handleSave()}
            className="rounded bg-[#0F4C81] px-4 py-1 font-medium text-white hover:bg-[#0D3D68] disabled:opacity-50"
          >
            {busy ? "Saving..." : "Save & Install"}
          </button>
        </div>
      </div>
    </div>
  );
};
