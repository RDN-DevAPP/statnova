import React, { useEffect, useState } from "react";
import { Check, Copy, FileCode2, SlidersHorizontal } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../lib/tauriApi";
import { useAppStore } from "../../store/useAppStore";
import type { PivotTable, RenderedPivotGrid } from "../../types/ipc";

interface PivotTableRendererProps {
  nodeId: string;
  table: PivotTable;
  onOpenEditor?: (nodeId: string, activeLayers: number[]) => void;
  compact?: boolean;
}

export async function copyRichTableToClipboard(
  nodeId: string,
  activeLayers: number[],
): Promise<void> {
  const payload = await tauriApi.getPivotClipboardPayload(nodeId, activeLayers);
  if (typeof ClipboardItem !== "undefined" && navigator.clipboard?.write) {
    try {
      const item = new ClipboardItem({
        "text/html": new Blob([payload.html], { type: "text/html" }),
        "text/plain": new Blob([payload.plain_text], { type: "text/plain" }),
      });
      await navigator.clipboard.write([item]);
      return;
    } catch {
      // Fall back to plain text clipboard below
    }
  }
  if (navigator.clipboard?.writeText) {
    await navigator.clipboard.writeText(payload.plain_text);
  }
}

export const PivotTableRenderer: React.FC<PivotTableRendererProps> = ({
  nodeId,
  table,
  onOpenEditor,
  compact = false,
}) => {
  const pushToast = useAppStore((s) => s.pushToast);
  const [activeLayers, setActiveLayers] = useState<number[]>(() =>
    new Array(table.layer_dimensions.length).fill(0),
  );
  const [grid, setGrid] = useState<RenderedPivotGrid | null>(null);
  const [copiedMode, setCopiedMode] = useState<"apa" | "latex" | null>(null);

  // Keep activeLayers length synchronized when user pivots dimensions in Editor
  useEffect(() => {
    setActiveLayers((prev) => {
      if (prev.length === table.layer_dimensions.length) return prev;
      return new Array(table.layer_dimensions.length).fill(0);
    });
  }, [table.layer_dimensions.length]);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const rendered = await tauriApi.renderPivotTable(nodeId, activeLayers, true, false);
        if (!cancelled) setGrid(rendered);
      } catch {
        // Fallback silently if node was just removed
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [nodeId, table, activeLayers]);

  const handleCopyApa = async () => {
    try {
      await copyRichTableToClipboard(nodeId, activeLayers);
      setCopiedMode("apa");
      pushToast(`Tabel '${table.title}' disalin (APA Rich HTML siap paste ke MS Word)`, "info");
      window.setTimeout(() => setCopiedMode(null), 1800);
    } catch (err) {
      pushToast(extractErrorMessage(err), "error");
    }
  };

  const handleCopyLatex = async () => {
    try {
      const payload = await tauriApi.getPivotClipboardPayload(nodeId, activeLayers);
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(payload.latex);
      }
      setCopiedMode("latex");
      pushToast(`LaTeX booktabs untuk '${table.title}' disalin ke clipboard`, "info");
      window.setTimeout(() => setCopiedMode(null), 1800);
    } catch (err) {
      pushToast(extractErrorMessage(err), "error");
    }
  };

  if (!grid) {
    return (
      <div className="p-2 text-[12.5px] text-[var(--snv-text-subtle)]">
        Rendering pivot table...
      </div>
    );
  }

  const isApa = grid.style === "apa_style" || grid.style === "academic";
  const isCompact = compact || grid.style === "compact";
  const headerDepth = Math.max(1, grid.col_header_rows.length);

  return (
    <div
      className="group relative rounded-sm border p-3 transition-colors"
      style={{
        backgroundColor: "var(--snv-surface)",
        borderColor: "var(--snv-border-subtle)",
      }}
      onDoubleClick={() => onOpenEditor?.(nodeId, activeLayers)}
    >
      {/* Top Row: Title + Quick Action Bar */}
      <div className="mb-1.5 flex flex-wrap items-center justify-between gap-2">
        <div
          className={`text-sm ${isApa ? "font-serif font-bold italic" : "font-bold"}`}
          style={{ color: isApa ? "var(--snv-text)" : "var(--snv-accent-text)" }}
        >
          {grid.title}
        </div>

        <div className="flex items-center gap-1 opacity-85 transition-opacity group-hover:opacity-100">
          <button
            type="button"
            onClick={(e) => {
              e.stopPropagation();
              void handleCopyApa();
            }}
            className="flex items-center gap-1 rounded-sm border px-2 py-0.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
            style={{ borderColor: "var(--snv-border)" }}
            title="Copy formatted APA table for MS Word / Google Docs"
          >
            {copiedMode === "apa" ? (
              <Check className="h-3.5 w-3.5 text-emerald-600" />
            ) : (
              <Copy className="h-3.5 w-3.5 text-[var(--snv-accent-text)]" />
            )}
            <span>Copy APA</span>
          </button>
          <button
            type="button"
            onClick={(e) => {
              e.stopPropagation();
              void handleCopyLatex();
            }}
            className="flex items-center gap-1 rounded-sm border px-2 py-0.5 text-[12.5px] hover:bg-[var(--snv-chrome-hover)]"
            style={{ borderColor: "var(--snv-border)" }}
            title="Copy publication-ready LaTeX booktabs snippet"
          >
            {copiedMode === "latex" ? (
              <Check className="h-3.5 w-3.5 text-emerald-600" />
            ) : (
              <FileCode2 className="h-3.5 w-3.5 text-violet-600 dark:text-violet-400" />
            )}
            <span>LaTeX</span>
          </button>
          {onOpenEditor && (
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                onOpenEditor(nodeId, activeLayers);
              }}
              className="flex items-center gap-1 rounded-sm border px-2 py-0.5 text-[12.5px] font-medium hover:bg-[var(--snv-chrome-hover)]"
              style={{ borderColor: "var(--snv-accent-text)", color: "var(--snv-accent-text)" }}
              title="Double-click table or click here to open Interactive Pivot Table Editor"
            >
              <SlidersHorizontal className="h-3.5 w-3.5" />
              <span>Edit Pivot</span>
            </button>
          )}
        </div>
      </div>

      {/* Interactive Layer Selectors (for 3D+ tables) */}
      {grid.layer_selectors.length > 0 && (
        <div
          className="mb-2 flex flex-wrap items-center gap-2 rounded-sm border px-2.5 py-1.5 text-[12.5px]"
          style={{
            backgroundColor: "var(--snv-surface-muted)",
            borderColor: "var(--snv-border-subtle)",
          }}
        >
          <span className="font-semibold text-[var(--snv-text-subtle)]">Layer:</span>
          {grid.layer_selectors.map((sel, idx) => (
            <label key={sel.dimension_name} className="flex items-center gap-1">
              <span className="font-medium">{sel.dimension_name} =</span>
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
                onClick={(e) => e.stopPropagation()}
                className="rounded-sm border px-1.5 py-0.5 text-[12.5px]"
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

      {/* Rendered Multidimensional Table */}
      <div className="overflow-x-auto">
        <table
          className={`min-w-[360px] border-collapse ${isApa ? "font-serif" : "font-sans"} ${
            isCompact ? "text-xs" : "text-[13px]"
          }`}
          style={{
            borderTop: isApa ? "2px solid currentColor" : "1px solid var(--snv-border)",
            borderBottom: isApa ? "2px solid currentColor" : "1px solid var(--snv-border)",
          }}
        >
          <thead>
            {grid.col_header_rows.map((hRow, hIdx) => {
              const isLastHeader = hIdx + 1 === headerDepth;
              return (
                <tr
                  key={hIdx}
                  style={{
                    backgroundColor: isApa ? "transparent" : "var(--snv-header-bg)",
                  }}
                >
                  {hIdx === 0 &&
                    grid.row_dim_titles.map((title, sIdx) => (
                      <th
                        key={`stub-${sIdx}`}
                        rowSpan={headerDepth}
                        className={`${isCompact ? "px-2 py-0.5" : "px-2.5 py-1.5"} text-left align-bottom font-semibold`}
                        style={{
                          borderBottom: isApa
                            ? "1px solid currentColor"
                            : "1.5px solid var(--snv-border)",
                          borderRight: isApa ? "none" : "1px solid var(--snv-border)",
                        }}
                      >
                        {title}
                      </th>
                    ))}
                  {hRow.map((hc, cIdx) => (
                    <th
                      key={`col-${hIdx}-${cIdx}`}
                      colSpan={hc.col_span}
                      className={`${isCompact ? "px-2 py-0.5" : "px-2.5 py-1.5"} font-semibold ${
                        hc.col_span > 1 ? "text-center" : "text-right"
                      }`}
                      style={{
                        borderBottom: isLastHeader
                          ? isApa
                            ? "1px solid currentColor"
                            : "1.5px solid var(--snv-border)"
                          : isApa
                            ? "0.5px solid currentColor"
                            : "1px solid var(--snv-border)",
                        borderRight: isApa ? "none" : "1px solid var(--snv-border)",
                      }}
                    >
                      {hc.label}
                    </th>
                  ))}
                </tr>
              );
            })}
          </thead>
          <tbody>
            {grid.body_rows.map((row, rIdx) => (
              <tr
                key={rIdx}
                style={{
                  backgroundColor:
                    !isApa && rIdx % 2 === 1 ? "var(--snv-surface-muted)" : "transparent",
                }}
              >
                {row.row_headers.map((rh, sIdx) => {
                  if (rh.is_vmerge_continuation) return null;
                  return (
                    <th
                      key={`rh-${sIdx}`}
                      rowSpan={rh.row_span}
                      className={`${isCompact ? "px-2 py-0.5" : "px-2.5 py-1"} text-left align-top font-normal`}
                      style={{
                        borderBottom: isApa ? "none" : "1px solid var(--snv-border-subtle)",
                        borderRight: isApa ? "none" : "1px solid var(--snv-border-subtle)",
                      }}
                    >
                      {rh.label}
                    </th>
                  );
                })}
                {row.data_cells.map((dc, dIdx) => (
                  <td
                    key={`dc-${dIdx}`}
                    className={`${isCompact ? "px-2 py-0.5" : "px-2.5 py-1"} tabular-nums ${
                      dc.align === "right"
                        ? "text-right"
                        : dc.align === "center"
                          ? "text-center"
                          : "text-left"
                    }`}
                    style={{
                      borderBottom: isApa ? "none" : "1px solid var(--snv-border-subtle)",
                      borderRight: isApa ? "none" : "1px solid var(--snv-border-subtle)",
                    }}
                  >
                    {dc.formatted_text}
                    {dc.footnote_refs.length > 0 && (
                      <sup className="ml-0.5 text-[13px] font-semibold">
                        {dc.footnote_refs.join(",")}
                      </sup>
                    )}
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      {/* APA Caption & Footnotes */}
      {grid.caption && (
        <div className="mt-1.5 text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
          <em>Note.</em> {grid.caption}
        </div>
      )}
      {grid.footnotes.length > 0 && (
        <div className="mt-1 space-y-0.5 text-[12.5px]" style={{ color: "var(--snv-text-muted)" }}>
          {grid.footnotes.map(([k, v]) => (
            <div key={k}>
              <sup className="mr-1 font-semibold">{k}</sup>
              <span>{v}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
};
