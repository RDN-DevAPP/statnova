import React, { useEffect, useRef, useState } from "react";
import { Download, Plus, Sliders, Trash2, X } from "lucide-react";
import { extractErrorMessage, tauriApi } from "../../lib/tauriApi";
import { useAppStore } from "../../store/useAppStore";
import type { ChartSpec } from "../../types/ipc";
import { EChartCanvas, type EChartCanvasHandle } from "./EChartCanvas";
import {
  getEditorConfig,
  type ChartAnnotation,
  type ChartPaletteId,
  type FitLineKind,
} from "./echartsAdapter";

interface ChartEditorModalProps {
  nodeId: string;
  spec: ChartSpec;
  onClose: () => void;
}

function downloadDataUrl(url: string, filename: string) {
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  document.body.removeChild(a);
}

export const ChartEditorModal: React.FC<ChartEditorModalProps> = ({ nodeId, spec, onClose }) => {
  const isDark = useAppStore((s) => s.uiPrefs.theme === "modern_dark");
  const pushToast = useAppStore((s) => s.pushToast);
  const canvasRef = useRef<EChartCanvasHandle | null>(null);
  const svgCanvasRef = useRef<EChartCanvasHandle | null>(null);

  const initEd = getEditorConfig(spec);
  const [title, setTitle] = useState(spec.title);
  const [subtitle, setSubtitle] = useState(spec.subtitle ?? "");
  const [xLabel, setXLabel] = useState(initEd.xLabel ?? "");
  const [yLabel, setYLabel] = useState(initEd.yLabel ?? "");
  const [xScale, setXScale] = useState<"value" | "log">(initEd.xScale ?? "value");
  const [yScale, setYScale] = useState<"value" | "log">(initEd.yScale ?? "value");
  const [xMin, setXMin] = useState(initEd.xMin != null ? String(initEd.xMin) : "");
  const [xMax, setXMax] = useState(initEd.xMax != null ? String(initEd.xMax) : "");
  const [yMin, setYMin] = useState(initEd.yMin != null ? String(initEd.yMin) : "");
  const [yMax, setYMax] = useState(initEd.yMax != null ? String(initEd.yMax) : "");
  const [legendPosition, setLegendPosition] = useState<"top" | "bottom" | "right" | "none">(
    initEd.legendPosition ?? "bottom",
  );
  const [palette, setPalette] = useState<ChartPaletteId>(initEd.palette ?? "spss_classic");
  const [fitLine, setFitLine] = useState<FitLineKind>(initEd.fitLine ?? "none");
  const [annotations, setAnnotations] = useState<ChartAnnotation[]>(initEd.annotations ?? []);
  const [newAnnText, setNewAnnText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setTitle(spec.title);
    setSubtitle(spec.subtitle ?? "");
  }, [spec]);

  const parseOptNum = (s: string): number | null => {
    const trimmed = s.trim();
    if (!trimmed) return null;
    const n = Number(trimmed);
    return Number.isFinite(n) ? n : null;
  };

  const editedSpec: ChartSpec = {
    ...spec,
    title,
    subtitle: subtitle.trim() || null,
    spec_json: {
      ...(typeof spec.spec_json === "object" && spec.spec_json !== null ? spec.spec_json : {}),
      editor: {
        palette,
        xLabel: xLabel.trim() || undefined,
        yLabel: yLabel.trim() || undefined,
        xScale,
        yScale,
        xMin: parseOptNum(xMin),
        xMax: parseOptNum(xMax),
        yMin: parseOptNum(yMin),
        yMax: parseOptNum(yMax),
        legendPosition,
        fitLine,
        annotations,
      },
    },
  };

  const handleApply = async () => {
    setBusy(true);
    setError(null);
    try {
      const pngDataUrl = canvasRef.current?.exportDataUrl({ type: "png", pixelRatio: 2 }) ?? undefined;
      const finalSpec: ChartSpec = {
        ...editedSpec,
        spec_json: {
          ...(editedSpec.spec_json as Record<string, unknown>),
          rendered_png_data_url: pngDataUrl,
        },
      };
      await tauriApi.updateChartSpec(nodeId, finalSpec);
      pushToast("Perubahan Chart Editor disimpan (mendukung Undo/Redo)", "info");
      onClose();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const handleExportPng = () => {
    const url = canvasRef.current?.exportDataUrl({ type: "png", pixelRatio: 3 });
    if (url) {
      downloadDataUrl(url, `${title.replace(/\W+/g, "_") || "chart"}_300dpi.png`);
      pushToast("Grafik diekspor sebagai PNG (300 DPI)", "info");
    }
  };

  const handleExportSvg = () => {
    const url = svgCanvasRef.current?.exportDataUrl({ type: "svg", pixelRatio: 1 });
    if (url) {
      downloadDataUrl(url, `${title.replace(/\W+/g, "_") || "chart"}.svg`);
      pushToast("Grafik diekspor sebagai SVG vektor", "info");
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
      <div className="flex w-full max-w-5xl max-h-[92vh] flex-col rounded border border-slate-300 dark:border-slate-700 bg-white dark:bg-slate-900 text-slate-900 dark:text-slate-100 shadow-2xl overflow-hidden text-xs">
        <div className="flex items-center justify-between border-b border-slate-200 dark:border-slate-700 px-4 py-2.5 bg-slate-100 dark:bg-slate-800">
          <div className="flex items-center gap-2 font-semibold text-sm">
            <Sliders className="h-4 w-4 text-[var(--snv-accent-text)]" />
            <span>Interactive Chart Editor</span>
          </div>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={handleExportPng}
              className="flex items-center gap-1 rounded border border-slate-300 dark:border-slate-600 px-2 py-1 hover:bg-slate-200 dark:hover:bg-slate-700"
            >
              <Download className="h-3.5 w-3.5" />
              <span>Export PNG (300 DPI)</span>
            </button>
            <button
              type="button"
              onClick={handleExportSvg}
              className="flex items-center gap-1 rounded border border-slate-300 dark:border-slate-600 px-2 py-1 hover:bg-slate-200 dark:hover:bg-slate-700"
            >
              <Download className="h-3.5 w-3.5" />
              <span>Export SVG</span>
            </button>
            <button type="button" onClick={onClose} className="p-1 hover:bg-slate-200 dark:hover:bg-slate-700 rounded">
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        <div className="grid grid-cols-12 gap-4 p-4 overflow-y-auto flex-1">
          <div className="col-span-7 flex flex-col gap-2">
            <div className="rounded border border-slate-200 dark:border-slate-700 p-2 bg-white dark:bg-slate-950">
              <EChartCanvas ref={canvasRef} spec={editedSpec} isDark={isDark} height={360} />
            </div>
            {/* Hidden SVG renderer for crisp vector SVG export */}
            <div className="sr-only" aria-hidden="true">
              <EChartCanvas
                ref={svgCanvasRef}
                spec={editedSpec}
                isDark={false}
                renderer="svg"
                height={360}
              />
            </div>
            {error && (
              <div className="rounded border border-red-300 bg-red-50 p-2 text-red-800 dark:border-red-800 dark:bg-red-950/70 dark:text-red-200">{error}</div>
            )}
          </div>

          <div className="col-span-5 space-y-2.5 overflow-y-auto pr-1">
            <div className="grid grid-cols-2 gap-2">
              <label className="flex flex-col gap-1 col-span-2">
                <span className="font-medium">Title:</span>
                <input
                  type="text"
                  value={title}
                  onChange={(e) => setTitle(e.target.value)}
                  className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
                />
              </label>
              <label className="flex flex-col gap-1 col-span-2">
                <span>Subtitle:</span>
                <input
                  type="text"
                  value={subtitle}
                  onChange={(e) => setSubtitle(e.target.value)}
                  className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
                />
              </label>
              <label className="flex flex-col gap-1">
                <span>X-Axis Label:</span>
                <input
                  type="text"
                  value={xLabel}
                  onChange={(e) => setXLabel(e.target.value)}
                  className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
                />
              </label>
              <label className="flex flex-col gap-1">
                <span>Y-Axis Label:</span>
                <input
                  type="text"
                  value={yLabel}
                  onChange={(e) => setYLabel(e.target.value)}
                  className="border rounded px-2 py-1 bg-white dark:bg-slate-800"
                />
              </label>
              <label className="flex flex-col gap-1">
                <span>X Scale:</span>
                <select
                  value={xScale}
                  onChange={(e) => setXScale(e.target.value as "value" | "log")}
                  className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="value">Linear</option>
                  <option value="log">Logarithmic</option>
                </select>
              </label>
              <label className="flex flex-col gap-1">
                <span>Y Scale:</span>
                <select
                  value={yScale}
                  onChange={(e) => setYScale(e.target.value as "value" | "log")}
                  className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="value">Linear</option>
                  <option value="log">Logarithmic</option>
                </select>
              </label>
              <label className="flex flex-col gap-1">
                <span>X Min / Max:</span>
                <div className="flex gap-1">
                  <input
                    type="text"
                    value={xMin}
                    onChange={(e) => setXMin(e.target.value)}
                    placeholder="Auto"
                    className="w-1/2 border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                  />
                  <input
                    type="text"
                    value={xMax}
                    onChange={(e) => setXMax(e.target.value)}
                    placeholder="Auto"
                    className="w-1/2 border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                  />
                </div>
              </label>
              <label className="flex flex-col gap-1">
                <span>Y Min / Max:</span>
                <div className="flex gap-1">
                  <input
                    type="text"
                    value={yMin}
                    onChange={(e) => setYMin(e.target.value)}
                    placeholder="Auto"
                    className="w-1/2 border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                  />
                  <input
                    type="text"
                    value={yMax}
                    onChange={(e) => setYMax(e.target.value)}
                    placeholder="Auto"
                    className="w-1/2 border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                  />
                </div>
              </label>
              <label className="flex flex-col gap-1">
                <span>Color Palette:</span>
                <select
                  value={palette}
                  onChange={(e) => setPalette(e.target.value as ChartPaletteId)}
                  className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="spss_classic">SPSS Classic</option>
                  <option value="apa_grayscale">APA Grayscale</option>
                  <option value="academic_blue">Academic Blue</option>
                  <option value="colorblind_safe">Colorblind-Safe (Okabe-Ito)</option>
                </select>
              </label>
              <label className="flex flex-col gap-1">
                <span>Legend Position:</span>
                <select
                  value={legendPosition}
                  onChange={(e) =>
                    setLegendPosition(e.target.value as "top" | "bottom" | "right" | "none")
                  }
                  className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="bottom">Bottom</option>
                  <option value="top">Top</option>
                  <option value="right">Right</option>
                  <option value="none">Hidden</option>
                </select>
              </label>
              <label className="flex flex-col gap-1 col-span-2">
                <span>Fit Line (Scatter):</span>
                <select
                  value={fitLine}
                  onChange={(e) => setFitLine(e.target.value as FitLineKind)}
                  className="border rounded px-1.5 py-1 bg-white dark:bg-slate-800"
                >
                  <option value="none">None</option>
                  <option value="linear">Linear (OLS)</option>
                  <option value="quadratic">Quadratic (Polynomial deg 2)</option>
                  <option value="loess">LOESS (Local Linear)</option>
                </select>
              </label>
            </div>

            <div className="border-t border-slate-200 dark:border-slate-700 pt-2 space-y-1.5">
              <div className="font-medium">Text Annotations:</div>
              <div className="flex gap-1">
                <input
                  type="text"
                  value={newAnnText}
                  onChange={(e) => setNewAnnText(e.target.value)}
                  placeholder="Add annotation text..."
                  className="flex-1 border rounded px-2 py-1 bg-white dark:bg-slate-800"
                />
                <button
                  type="button"
                  onClick={() => {
                    if (!newAnnText.trim()) return;
                    setAnnotations((prev) => [
                      ...prev,
                      { text: newAnnText.trim(), x: 20 + prev.length * 10, y: 20 + prev.length * 8 },
                    ]);
                    setNewAnnText("");
                  }}
                  className="flex items-center gap-1 rounded border px-2 py-1 hover:bg-slate-100 dark:hover:bg-slate-800"
                >
                  <Plus className="h-3.5 w-3.5" />
                  <span>Add</span>
                </button>
              </div>
              {annotations.map((ann, idx) => (
                <div key={idx} className="flex items-center justify-between rounded bg-slate-100 dark:bg-slate-800 px-2 py-1">
                  <span className="truncate">{ann.text}</span>
                  <button
                    type="button"
                    onClick={() => setAnnotations((prev) => prev.filter((_, i) => i !== idx))}
                    className="text-slate-500 dark:text-slate-300 hover:text-red-500"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              ))}
            </div>
          </div>
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-slate-200 dark:border-slate-700 px-4 py-2.5 bg-slate-50 dark:bg-slate-800/70">
          <button
            type="button"
            onClick={onClose}
            className="rounded border border-slate-300 dark:border-slate-600 px-3 py-1 hover:bg-slate-100 dark:hover:bg-slate-700"
          >
            Cancel
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={() => void handleApply()}
            className="rounded bg-[#0F4C81] px-4 py-1 font-medium text-white hover:bg-[#0D3D68] disabled:opacity-50"
          >
            {busy ? "Saving..." : "Apply"}
          </button>
        </div>
      </div>
    </div>
  );
};
