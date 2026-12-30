import React, { useEffect, useState } from "react";
import {
  ArrowLeftRight,
  Copy,
  FileCode2,
  GripVertical,
  Plus,
  Redo2,
  Trash2,
  Undo2,
  X,
} from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../lib/tauriApi";
import { useAppStore } from "../../store/useAppStore";
import type {
  DimensionTray,
  OutputCellValue,
  PivotAction,
  RenderedPivotGrid,
  TableStylePreset,
} from "../../types/ipc";
import { copyRichTableToClipboard } from "./PivotTableRenderer";

interface PivotTableEditorModalProps {
  nodeId: string | null;
  initialLayers: number[];
  onClose: () => void;
}

export const PivotTableEditorModal: React.FC<PivotTableEditorModalProps> = ({
  nodeId,
  initialLayers,
  onClose,
}) => {
  const outputSnapshot = useAppStore((s) => s.outputSnapshot);
  const undoOutputEdit = useAppStore((s) => s.undoOutputEdit);
  const redoOutputEdit = useAppStore((s) => s.redoOutputEdit);
  const pushToast = useAppStore((s) => s.pushToast);

  const [activeLayers, setActiveLayers] = useState<number[]>(initialLayers);
  const [showFootnotes, setShowFootnotes] = useState(true);
  const [hideEmptyRows, setHideEmptyRows] = useState(false);
  const [grid, setGrid] = useState<RenderedPivotGrid | null>(null);
  const [titleDraft, setTitleDraft] = useState("");
  const [captionDraft, setCaptionDraft] = useState("");
  const [fnKey, setFnKey] = useState("");
  const [fnText, setFnText] = useState("");
  const [decimalsDraft, setDecimalsDraft] = useState(2);
  const [editingCell, setEditingCell] = useState<{ coords: number[]; text: string } | null>(null);
  const [dragSource, setDragSource] = useState<{ tray: DimensionTray; index: number } | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setActiveLayers(initialLayers);
  }, [nodeId, initialLayers]);

  const reloadGrid = async (targetId: string, layers: number[]) => {
    try {
      const rendered = await tauriApi.renderPivotTable(
        targetId,
        layers,
        showFootnotes,
        hideEmptyRows,
      );
      setGrid(rendered);
      setTitleDraft(rendered.title);
      setCaptionDraft(rendered.caption ?? "");
      if (layers.length !== rendered.layer_dim_names.length) {
        setActiveLayers(new Array(rendered.layer_dim_names.length).fill(0));
      }
    } catch (err) {
      pushToast(extractErrorMessage(err), "error");
    }
  };

  useEffect(() => {
    if (!nodeId) return;
    void reloadGrid(nodeId, activeLayers);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [nodeId, outputSnapshot, activeLayers, showFootnotes, hideEmptyRows]);

  if (!nodeId || !grid) return null;

  const dispatchAction = async (action: PivotAction) => {
    setBusy(true);
    try {
      await tauriApi.applyPivotAction(nodeId, action);
    } catch (err) {
      pushToast(extractErrorMessage(err), "error");
    } finally {
      setBusy(false);
    }
  };

  const commitCellEdit = async () => {
    if (!editingCell) return;
    const raw = editingCell.text.trim();
    let value: OutputCellValue;
    if (raw === "") {
      value = { kind: "empty" };
    } else if (raw === ".") {
      value = { kind: "missing" };
    } else if (/^-?\d+$/.test(raw)) {
      value = { kind: "integer", value: Number.parseInt(raw, 10) };
    } else {
      const parsed = Number(raw);
      if (Number.isFinite(parsed)) {
        value = { kind: "number", value: { value: parsed, decimals: decimalsDraft } };
      } else {
        value = { kind: "text", value: raw };
      }
    }
    const coords = editingCell.coords;
    setEditingCell(null);
    await dispatchAction({ action: "set_cell_value", coords, value });
  };

  const renderTray = (tray: DimensionTray, label: string, dims: string[]) => (
    <div
      onDragOver={(e) => e.preventDefault()}
      onDrop={(e) => {
        e.preventDefault();
        if (!dragSource) return;
        if (dragSource.tray !== tray) {
          void dispatchAction({
            action: "move_dimension",
            from_tray: dragSource.tray,
            from_index: dragSource.index,
            to_tray: tray,
            to_index: dims.length,
          });
        }
        setDragSource(null);
      }}
      className="flex min-h-[54px] flex-col rounded-sm border p-2"
      style={{
        backgroundColor: "var(--snv-surface-muted)",
        borderColor: "var(--snv-border)",
      }}
    >
      <div className="mb-1 text-xs font-semibold uppercase tracking-wider text-[var(--snv-text-subtle)]">
        {label} ({dims.length})
      </div>
      <div className="flex flex-wrap gap-1">
        {dims.length === 0 ? (
          <span className="text-[12.5px] italic text-[var(--snv-text-subtle)]">Drop dimension here</span>
        ) : (
          dims.map((name, idx) => (
            <div
              key={`${tray}-${name}-${idx}`}
              draggable
              onDragStart={() => setDragSource({ tray, index: idx })}
              onDragEnd={() => setDragSource(null)}
              className="flex cursor-grab items-center gap-1 rounded-sm border px-1.5 py-0.5 text-[12.5px] font-medium shadow-xs"
              style={{
                backgroundColor: "var(--snv-surface)",
                borderColor: "var(--snv-accent)",
              }}
            >
              <GripVertical className="h-3 w-3 text-[var(--snv-text-subtle)]" />
              <span>{name}</span>
              <div className="ml-1 flex items-center gap-0.5 text-[13px]">
                {tray !== "layer" && (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() =>
                      void dispatchAction({
                        action: "move_dimension",
                        from_tray: tray,
                        from_index: idx,
                        to_tray: "layer",
                        to_index: grid.layer_dim_names.length,
                      })
                    }
                    className="rounded-xs bg-slate-200 px-1.5 text-slate-800 hover:bg-slate-300 dark:bg-slate-700 dark:text-slate-100 dark:hover:bg-slate-600"
                    title="Move to Layer Tray"
                  >
                    L
                  </button>
                )}
                {tray !== "row" && (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() =>
                      void dispatchAction({
                        action: "move_dimension",
                        from_tray: tray,
                        from_index: idx,
                        to_tray: "row",
                        to_index: grid.row_dim_titles.length,
                      })
                    }
                    className="rounded-xs bg-sky-100 px-1.5 text-sky-900 hover:bg-sky-200 dark:bg-sky-900/60 dark:text-sky-100 dark:hover:bg-sky-800/70"
                    title="Move to Row Tray"
                  >
                    R
                  </button>
                )}
                {tray !== "column" && (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() =>
                      void dispatchAction({
                        action: "move_dimension",
                        from_tray: tray,
                        from_index: idx,
                        to_tray: "column",
                        to_index: grid.col_dim_names.length,
                      })
                    }
                    className="rounded-xs bg-indigo-100 px-1.5 text-indigo-900 hover:bg-indigo-200 dark:bg-indigo-900/60 dark:text-indigo-100 dark:hover:bg-indigo-800/70"
                    title="Move to Column Tray"
                  >
                    C
                  </button>
                )}
              </div>
            </div>
          ))
        )}
      </div>
    </div>
  );

  const isApa = grid.style === "apa_style" || grid.style === "academic";
  const headerDepth = Math.max(1, grid.col_header_rows.length);

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-3">
      <div
        className="flex max-h-[92vh] w-full max-w-[1040px] flex-col rounded-sm border shadow-2xl"
        style={{
          backgroundColor: "var(--snv-surface)",
          borderColor: "var(--snv-border)",
          color: "var(--snv-text)",
        }}
      >
        {/* Header Bar */}
        <div
          className="flex items-center justify-between border-b px-3 py-2"
          style={{ backgroundColor: "var(--snv-chrome-bg)", borderColor: "var(--snv-border)" }}
        >
          <div className="flex items-center gap-2 text-[12.5px] font-semibold">
            <span>Pivot Table Editor — {grid.title}</span>
          </div>
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              disabled={!outputSnapshot?.can_undo}
              onClick={() => void undoOutputEdit()}
              className="flex items-center gap-1 rounded-sm border px-2 py-0.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)] disabled:opacity-40"
              style={{ borderColor: "var(--snv-border)" }}
              title={outputSnapshot?.undo_label ?? "Undo"}
            >
              <Undo2 className="h-3.5 w-3.5" />
              <span>Undo</span>
            </button>
            <button
              type="button"
              disabled={!outputSnapshot?.can_redo}
              onClick={() => void redoOutputEdit()}
              className="flex items-center gap-1 rounded-sm border px-2 py-0.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)] disabled:opacity-40"
              style={{ borderColor: "var(--snv-border)" }}
              title={outputSnapshot?.redo_label ?? "Redo"}
            >
              <Redo2 className="h-3.5 w-3.5" />
              <span>Redo</span>
            </button>
            <button
              type="button"
              onClick={() => {
                void copyRichTableToClipboard(nodeId, activeLayers).then(() =>
                  pushToast("Tabel APA disalin ke clipboard (siap paste ke MS Word)", "info"),
                );
              }}
              className="flex items-center gap-1 rounded-sm border px-2 py-0.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <Copy className="h-3.5 w-3.5 text-[var(--snv-accent-text)]" />
              <span>Copy APA</span>
            </button>
            <button
              type="button"
              onClick={() => {
                void tauriApi.getPivotClipboardPayload(nodeId, activeLayers).then((p) => {
                  void navigator.clipboard?.writeText(p.latex);
                  pushToast("LaTeX booktabs disalin ke clipboard", "info");
                });
              }}
              className="flex items-center gap-1 rounded-sm border px-2 py-0.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <FileCode2 className="h-3.5 w-3.5 text-[#7C3AED]" />
              <span>Copy LaTeX</span>
            </button>
            <button
              type="button"
              onClick={onClose}
              className="ml-1 rounded-sm p-1 hover:bg-[var(--snv-chrome-hover)]"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        {/* Body */}
        <div className="flex-1 space-y-3 overflow-y-auto p-3.5 text-[12px]">
          {/* Pivoting Trays + Style Controls */}
          <div className="grid grid-cols-12 gap-2.5">
            <div className="col-span-4">
              {renderTray("layer", "Layer Tray", grid.layer_dim_names)}
            </div>
            <div className="col-span-4">
              {renderTray("row", "Row Tray", grid.row_dim_titles)}
            </div>
            <div className="col-span-4">
              {renderTray("column", "Column Tray", grid.col_dim_names)}
            </div>
          </div>

          <div
            className="flex flex-wrap items-center justify-between gap-2 rounded-sm border px-2.5 py-1.5 text-[13px]"
            style={{
              backgroundColor: "var(--snv-surface-muted)",
              borderColor: "var(--snv-border)",
            }}
          >
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                disabled={busy}
                onClick={() => void dispatchAction({ action: "transpose_rows_and_columns" })}
                className="flex items-center gap-1 rounded-sm px-2.5 py-1 text-[13px] font-medium text-white disabled:opacity-50"
                style={{ backgroundColor: "var(--snv-accent)" }}
              >
                <ArrowLeftRight className="h-3.5 w-3.5" />
                <span>Transpose Rows & Columns</span>
              </button>

              <label className="flex items-center gap-1">
                <span className="font-medium">TableLook:</span>
                <select
                  value={grid.style}
                  onChange={(e) =>
                    void dispatchAction({
                      action: "set_style_preset",
                      preset: e.target.value as TableStylePreset,
                    })
                  }
                  className="rounded-sm border px-1.5 py-0.5 text-[13px]"
                  style={{
                    backgroundColor: "var(--snv-surface)",
                    borderColor: "var(--snv-border)",
                  }}
                >
                  <option value="apa_style">APA Style (7th Ed.)</option>
                  <option value="spss_classic">SPSS Classic</option>
                  <option value="compact">Compact</option>
                  <option value="academic">Academic Journal</option>
                </select>
              </label>

              <div className="flex items-center gap-1">
                <span className="font-medium">Decimals:</span>
                <button
                  type="button"
                  onClick={() => {
                    const next = Math.max(0, decimalsDraft - 1);
                    setDecimalsDraft(next);
                    void dispatchAction({ action: "set_table_decimals", decimals: next });
                  }}
                  className="h-6 w-6 rounded-sm border font-bold hover:bg-[var(--snv-chrome-hover)]"
                  style={{ borderColor: "var(--snv-border)" }}
                >
                  −
                </button>
                <span className="w-5 text-center font-mono">{decimalsDraft}</span>
                <button
                  type="button"
                  onClick={() => {
                    const next = Math.min(8, decimalsDraft + 1);
                    setDecimalsDraft(next);
                    void dispatchAction({ action: "set_table_decimals", decimals: next });
                  }}
                  className="h-6 w-6 rounded-sm border font-bold hover:bg-[var(--snv-chrome-hover)]"
                  style={{ borderColor: "var(--snv-border)" }}
                >
                  +
                </button>
              </div>
            </div>

            <div className="flex items-center gap-3">
              <label className="flex items-center gap-1">
                <input
                  type="checkbox"
                  checked={showFootnotes}
                  onChange={(e) => setShowFootnotes(e.target.checked)}
                />
                <span>Show Footnotes</span>
              </label>
              <label className="flex items-center gap-1">
                <input
                  type="checkbox"
                  checked={hideEmptyRows}
                  onChange={(e) => setHideEmptyRows(e.target.checked)}
                />
                <span>Hide Empty Rows</span>
              </label>
            </div>
          </div>

          {/* Live Layer Selector */}
          {grid.layer_selectors.length > 0 && (
            <div className="flex flex-wrap items-center gap-2 text-[13px]">
              <span className="font-semibold">Active Layer Slice:</span>
              {grid.layer_selectors.map((sel, idx) => (
                <label key={sel.dimension_name} className="flex items-center gap-1">
                  <span>{sel.dimension_name} =</span>
                  <select
                    value={sel.active_index}
                    onChange={(e) => {
                      const nextVal = Number(e.target.value);
                      setActiveLayers((prev) => {
                        const copy = [...prev];
                        copy[idx] = nextVal;
                        return copy;
                      });
                    }}
                    className="rounded-sm border px-2 py-0.5"
                    style={{
                      backgroundColor: "var(--snv-surface)",
                      borderColor: "var(--snv-border)",
                    }}
                  >
                    {sel.options.map((opt, oIdx) => (
                      <option key={oIdx} value={oIdx}>
                        {opt}
                      </option>
                    ))}
                  </select>
                </label>
              ))}
            </div>
          )}

          {/* Live Interactive Table Canvas (double-click any data cell to edit!) */}
          <div
            className="overflow-x-auto rounded-sm border p-3"
            style={{ borderColor: "var(--snv-border)" }}
          >
            <div className="mb-1 text-xs text-[var(--snv-text-subtle)]">
              Klik ganda sel data mana pun untuk mengedit nilainya secara langsung.
            </div>
            <table
              className={`min-w-[440px] border-collapse text-[12px] ${isApa ? "font-serif" : "font-sans"}`}
              style={{
                borderTop: isApa ? "2px solid currentColor" : "1px solid var(--snv-border)",
                borderBottom: isApa ? "2px solid currentColor" : "1px solid var(--snv-border)",
              }}
            >
              <thead>
                {grid.col_header_rows.map((hRow, hIdx) => (
                  <tr
                    key={hIdx}
                    style={{ backgroundColor: isApa ? "transparent" : "var(--snv-header-bg)" }}
                  >
                    {hIdx === 0 &&
                      grid.row_dim_titles.map((t, sIdx) => (
                        <th
                          key={sIdx}
                          rowSpan={headerDepth}
                          className="px-2.5 py-1.5 text-left align-bottom font-semibold"
                          style={{ borderBottom: "1px solid currentColor" }}
                        >
                          {t}
                        </th>
                      ))}
                    {hRow.map((hc, cIdx) => (
                      <th
                        key={cIdx}
                        colSpan={hc.col_span}
                        className={`px-2.5 py-1.5 font-semibold ${hc.col_span > 1 ? "text-center" : "text-right"}`}
                        style={{ borderBottom: "1px solid currentColor" }}
                      >
                        {hc.label}
                      </th>
                    ))}
                  </tr>
                ))}
              </thead>
              <tbody>
                {grid.body_rows.map((row, rIdx) => (
                  <tr key={rIdx}>
                    {row.row_headers.map((rh, sIdx) =>
                      rh.is_vmerge_continuation ? null : (
                        <th
                          key={sIdx}
                          rowSpan={rh.row_span}
                          className="px-2.5 py-1 text-left align-top font-normal"
                        >
                          {rh.label}
                        </th>
                      ),
                    )}
                    {row.data_cells.map((dc, dIdx) => {
                      const isEditing =
                        editingCell &&
                        editingCell.coords.join(",") === dc.coords.join(",");
                      return (
                        <td
                          key={dIdx}
                          onDoubleClick={() =>
                            setEditingCell({ coords: dc.coords, text: dc.formatted_text })
                          }
                          className={`cursor-pointer px-2.5 py-1 tabular-nums hover:bg-sky-50/60 dark:hover:bg-sky-900/30 ${
                            dc.align === "right"
                              ? "text-right"
                              : dc.align === "center"
                                ? "text-center"
                                : "text-left"
                          }`}
                        >
                          {isEditing ? (
                            <input
                              type="text"
                              autoFocus
                              value={editingCell.text}
                              onChange={(e) =>
                                setEditingCell({ ...editingCell, text: e.target.value })
                              }
                              onBlur={() => void commitCellEdit()}
                              onKeyDown={(e) => {
                                if (e.key === "Enter") void commitCellEdit();
                                if (e.key === "Escape") setEditingCell(null);
                              }}
                              className="w-20 rounded-xs border px-1 text-right font-mono text-[13px]"
                              style={{
                                backgroundColor: "var(--snv-surface)",
                                borderColor: "var(--snv-accent)",
                              }}
                            />
                          ) : (
                            <>
                              {dc.formatted_text}
                              {dc.footnote_refs.length > 0 && (
                                <sup className="ml-0.5 text-[13px] font-semibold">
                                  {dc.footnote_refs.join(",")}
                                </sup>
                              )}
                            </>
                          )}
                        </td>
                      );
                    })}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>

          {/* Title, Caption & Footnote Editor */}
          <div className="grid grid-cols-2 gap-3">
            <div
              className="space-y-2 rounded-sm border p-2.5"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <div className="text-[12.5px] font-semibold">Title & Caption</div>
              <input
                type="text"
                value={titleDraft}
                onChange={(e) => setTitleDraft(e.target.value)}
                placeholder="Table title"
                className="w-full rounded-sm border px-2 py-1 text-[13px]"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
              <input
                type="text"
                value={captionDraft}
                onChange={(e) => setCaptionDraft(e.target.value)}
                placeholder="Caption / Note."
                className="w-full rounded-sm border px-2 py-1 text-[13px]"
                style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
              />
              <button
                type="button"
                onClick={() =>
                  void dispatchAction({
                    action: "update_title",
                    title: titleDraft,
                    caption: captionDraft || null,
                  })
                }
                className="rounded-sm border px-2.5 py-0.5 text-[12.5px] font-medium hover:bg-[var(--snv-chrome-hover)]"
                style={{ borderColor: "var(--snv-border)" }}
              >
                Apply Title & Caption
              </button>
            </div>

            <div
              className="space-y-2 rounded-sm border p-2.5"
              style={{ borderColor: "var(--snv-border)" }}
            >
              <div className="text-[12.5px] font-semibold">Footnotes ({grid.footnotes.length})</div>
              <div className="max-h-20 space-y-1 overflow-y-auto text-[12.5px]">
                {grid.footnotes.map(([k, v]) => (
                  <div key={k} className="flex items-center justify-between gap-2">
                    <span className="truncate">
                      <sup>{k}</sup> {v}
                    </span>
                    <button
                      type="button"
                      onClick={() =>
                        void dispatchAction({ action: "remove_footnote", key: k })
                      }
                      className="text-red-600 dark:text-red-400"
                    >
                      <Trash2 className="h-3 w-3" />
                    </button>
                  </div>
                ))}
              </div>
              <div className="flex gap-1">
                <input
                  type="text"
                  value={fnKey}
                  onChange={(e) => setFnKey(e.target.value)}
                  placeholder="Key (c)"
                  className="w-16 rounded-sm border px-1.5 py-0.5 text-[12.5px]"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
                <input
                  type="text"
                  value={fnText}
                  onChange={(e) => setFnText(e.target.value)}
                  placeholder="Footnote text..."
                  className="flex-1 rounded-sm border px-1.5 py-0.5 text-[12.5px]"
                  style={{ backgroundColor: "var(--snv-surface)", borderColor: "var(--snv-border)" }}
                />
                <button
                  type="button"
                  onClick={() => {
                    if (!fnKey.trim() || !fnText.trim()) return;
                    void dispatchAction({
                      action: "upsert_footnote",
                      key: fnKey.trim(),
                      text: fnText.trim(),
                    });
                    setFnKey("");
                    setFnText("");
                  }}
                  className="flex items-center gap-0.5 rounded-sm border px-2 py-0.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
                  style={{ borderColor: "var(--snv-border)" }}
                >
                  <Plus className="h-3 w-3" />
                  <span>Add</span>
                </button>
              </div>
            </div>
          </div>
        </div>

        <div
          className="flex items-center justify-end border-t px-3.5 py-2"
          style={{ backgroundColor: "var(--snv-chrome-bg)", borderColor: "var(--snv-border)" }}
        >
          <button
            type="button"
            onClick={onClose}
            className="rounded-sm px-4 py-1 text-[12px] font-medium text-white"
            style={{ backgroundColor: "var(--snv-accent)" }}
          >
            Done
          </button>
        </div>
      </div>
    </div>
  );
};
