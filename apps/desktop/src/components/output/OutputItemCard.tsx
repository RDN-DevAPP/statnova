import React, { Suspense, lazy, useState } from "react";
import { AlertTriangle, BarChart3, Sliders } from "lucide-react";
import { useAppStore } from "../../store/useAppStore";
import type { OutputItem } from "../../types/ipc";
import { PivotTableRenderer } from "./PivotTableRenderer";

const ChartEditorModal = lazy(() =>
  import("../charts/ChartEditorModal").then((m) => ({ default: m.ChartEditorModal })),
);
const EChartCanvas = lazy(() =>
  import("../charts/EChartCanvas").then((m) => ({ default: m.EChartCanvas })),
);

interface OutputItemCardProps {
  nodeId: string;
  item: OutputItem;
  highlighted?: boolean;
  onOpenPivotEditor?: (nodeId: string, activeLayers: number[]) => void;
}

export const OutputItemCard: React.FC<OutputItemCardProps> = ({
  nodeId,
  item,
  highlighted = false,
  onOpenPivotEditor,
}) => {
  const isDark = useAppStore((s) => s.uiPrefs.theme === "modern_dark");
  const [chartEditorOpen, setChartEditorOpen] = useState(false);

  const ringStyle = highlighted
    ? { outline: "2px solid var(--snv-accent)", outlineOffset: "2px" }
    : undefined;

  switch (item.type) {
    case "title":
      return (
        <div id={`out-node-${nodeId}`} style={ringStyle} className="rounded-sm py-1">
          <h2 className="text-base font-bold" style={{ color: "var(--snv-accent-text)" }}>
            {item.data}
          </h2>
        </div>
      );

    case "notes":
      return (
        <div id={`out-node-${nodeId}`} style={ringStyle} className="rounded-sm">
          <div className="mb-1 text-[12.5px] font-semibold uppercase tracking-wider text-[var(--snv-text-subtle)]">
            Notes
          </div>
          <table className="w-full max-w-2xl border-collapse text-[13px]">
            <tbody>
              {item.data.map(([k, v], idx) => (
                <tr key={idx}>
                  <th
                    className="w-44 border px-2 py-1 text-left font-medium"
                    style={{
                      borderColor: "var(--snv-border)",
                      backgroundColor: "var(--snv-header-bg)",
                    }}
                  >
                    {k}
                  </th>
                  <td
                    className="border px-2 py-1 font-mono"
                    style={{ borderColor: "var(--snv-border)" }}
                  >
                    {v}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      );

    case "pivot_table":
      return (
        <div id={`out-node-${nodeId}`} style={ringStyle} className="rounded-sm">
          <PivotTableRenderer
            nodeId={nodeId}
            table={item.data}
            onOpenEditor={onOpenPivotEditor}
          />
        </div>
      );

    case "text_block":
      return (
        <div id={`out-node-${nodeId}`} style={ringStyle} className="rounded-sm">
          <pre
            className="overflow-x-auto whitespace-pre-wrap rounded-sm border p-2.5 font-mono text-[13px]"
            style={{
              borderColor: "var(--snv-border-subtle)",
              backgroundColor: "var(--snv-surface-muted)",
            }}
          >
            {item.data}
          </pre>
        </div>
      );

    case "warning":
      return (
        <div
          id={`out-node-${nodeId}`}
          style={ringStyle}
          className="flex items-start gap-2 rounded-sm border border-amber-400 bg-amber-50 p-2.5 text-[13px] text-amber-950 dark:border-amber-700 dark:bg-amber-950/70 dark:text-amber-200"
        >
          <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
          <span>{item.data}</span>
        </div>
      );

    case "chart":
      return (
        <div
          id={`out-node-${nodeId}`}
          style={{
            ...ringStyle,
            borderColor: "var(--snv-border)",
            backgroundColor: "var(--snv-surface)",
          }}
          className="rounded-sm border p-3.5"
        >
          <div className="mb-2 flex items-center justify-between">
            <div>
              <div className="flex items-center gap-1.5 text-[12.5px] font-semibold">
                <BarChart3 className="h-4 w-4 text-[#0F766E]" />
                <span>{item.data.title}</span>
              </div>
              {item.data.subtitle && (
                <div className="text-[12.5px] text-[var(--snv-text-muted)]">
                  {item.data.subtitle}
                </div>
              )}
            </div>
            <div className="flex items-center gap-2">
              <button
                type="button"
                onClick={() => setChartEditorOpen(true)}
                className="flex items-center gap-1 rounded-sm border px-2 py-0.5 text-xs hover:bg-slate-100 dark:hover:bg-slate-800"
                style={{ borderColor: "var(--snv-border)" }}
                title="Open Interactive Chart Editor (or double-click chart)"
              >
                <Sliders className="h-3 w-3" />
                <span>Edit Chart</span>
              </button>
              <span
                className="rounded-sm border px-2 py-0.5 font-mono text-xs uppercase"
                style={{ borderColor: "var(--snv-border)", color: "var(--snv-text-subtle)" }}
              >
                {item.data.chart_type}
              </span>
            </div>
          </div>
          <div
            className="rounded-sm border p-1.5"
            style={{
              borderColor: "var(--snv-border-subtle)",
              backgroundColor: "var(--snv-surface-muted)",
            }}
          >
            <Suspense
              fallback={
                <div className="flex h-[310px] items-center justify-center text-[12.5px] text-[var(--snv-text-muted)]">
                  Loading chart...
                </div>
              }
            >
              <EChartCanvas
                spec={item.data}
                isDark={isDark}
                height={310}
                onDoubleClick={() => setChartEditorOpen(true)}
              />
            </Suspense>
          </div>
          {chartEditorOpen && (
            <Suspense fallback={null}>
              <ChartEditorModal
                nodeId={nodeId}
                spec={item.data}
                onClose={() => setChartEditorOpen(false)}
              />
            </Suspense>
          )}
        </div>
      );
  }
};
