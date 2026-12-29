import React, { useEffect, useImperativeHandle, useRef } from "react";
import * as echarts from "echarts";
import type { ChartSpec } from "../../types/ipc";
import { chartSpecToEChartsOption } from "./echartsAdapter";

export interface EChartCanvasHandle {
  exportDataUrl: (opts: { type: "png" | "svg"; pixelRatio?: number }) => string | null;
}

interface EChartCanvasProps {
  spec: ChartSpec;
  isDark?: boolean;
  renderer?: "canvas" | "svg";
  height?: number;
  className?: string;
  onDoubleClick?: () => void;
}

export const EChartCanvas = React.forwardRef<EChartCanvasHandle, EChartCanvasProps>(
  ({ spec, isDark = false, renderer = "canvas", height = 300, className = "", onDoubleClick }, ref) => {
    const containerRef = useRef<HTMLDivElement | null>(null);
    const chartRef = useRef<echarts.ECharts | null>(null);

    useImperativeHandle(ref, () => ({
      exportDataUrl: ({ type, pixelRatio = 3 }) => {
        if (!chartRef.current) return null;
        return chartRef.current.getDataURL({
          type,
          pixelRatio,
          backgroundColor: isDark ? "#0F172A" : "#FFFFFF",
        });
      },
    }));

    useEffect(() => {
      const el = containerRef.current;
      if (!el) return;

      const chart = echarts.init(el, undefined, { renderer });
      chartRef.current = chart;

      const ro = new ResizeObserver(() => {
        chart.resize();
      });
      ro.observe(el);

      return () => {
        ro.disconnect();
        chart.dispose();
        chartRef.current = null;
      };
    }, [renderer]);

    useEffect(() => {
      const chart = chartRef.current;
      if (!chart) return;
      const option = chartSpecToEChartsOption(spec, isDark);
      chart.setOption(option, true);
    }, [spec, isDark]);

    return (
      <div
        ref={containerRef}
        onDoubleClick={onDoubleClick}
        style={{ height }}
        className={`w-full select-none ${className}`}
        title={onDoubleClick ? "Double-click to open Interactive Chart Editor" : undefined}
      />
    );
  },
);

EChartCanvas.displayName = "EChartCanvas";
