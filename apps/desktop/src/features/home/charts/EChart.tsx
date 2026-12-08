import { BarChart, GaugeChart, HeatmapChart, LineChart } from "echarts/charts";
import {
  CalendarComponent,
  GridComponent,
  LegendComponent,
  MarkLineComponent,
  TooltipComponent,
  VisualMapComponent,
} from "echarts/components";
import { getInstanceByDom, init, use, type ECharts, type EChartsCoreOption } from "echarts/core";
import { CanvasRenderer } from "echarts/renderers";
import { useEffect, useRef, useState, type MouseEventHandler } from "react";
import { cn } from "../../../shared/lib/cn";

use([
  BarChart,
  GaugeChart,
  HeatmapChart,
  LineChart,
  CalendarComponent,
  GridComponent,
  LegendComponent,
  MarkLineComponent,
  TooltipComponent,
  VisualMapComponent,
  CanvasRenderer,
]);

export interface ChartSeriesPalette {
  input: string;
  cacheRead: string;
  cacheWrite: string;
  output: string;
}

export interface ChartTheme {
  isLight: boolean;
  canvas: string;
  surface: string;
  elevated: string;
  muted: string;
  borderSubtle: string;
  borderDefault: string;
  borderStrong: string;
  textPrimary: string;
  textSecondary: string;
  textMuted: string;
  accent: string;
  success: string;
  warning: string;
  danger: string;
  shadowMd: string;
  fontUi: string;
  fontMono: string;
  series: ChartSeriesPalette;
  heatmapLevels: readonly [string, string, string, string, string];
}

const LIGHT_SERIES_PALETTE: ChartSeriesPalette = {
  input: "#2a78d6",
  cacheRead: "#0f9d6d",
  cacheWrite: "#4a3aa7",
  output: "#eb6834",
};

const DARK_SERIES_PALETTE: ChartSeriesPalette = {
  input: "#3987e5",
  cacheRead: "#199e70",
  cacheWrite: "#9085e9",
  output: "#d95926",
};

const LIGHT_HEATMAP_LEVELS = [
  "#eef2f7",
  "#bbf7d0",
  "#4ade80",
  "#16a34a",
  "#166534",
] as const;

const DARK_HEATMAP_LEVELS = [
  "#1d2432",
  "#12392b",
  "#166534",
  "#22c55e",
  "#4ade80",
] as const;

function readCssVar(styles: CSSStyleDeclaration, name: string, fallback: string): string {
  const value = styles.getPropertyValue(name).trim();
  return value || fallback;
}

export function readChartTheme(): ChartTheme {
  const root = document.documentElement;
  const isLight = root.dataset.theme === "default-light";
  const styles = getComputedStyle(root);

  return {
    isLight,
    canvas: readCssVar(styles, "--bg-canvas", isLight ? "#f5f7fa" : "#0b0d12"),
    surface: readCssVar(styles, "--bg-surface", isLight ? "#ffffff" : "#141821"),
    elevated: readCssVar(styles, "--bg-elevated", isLight ? "#ffffff" : "#1a202c"),
    muted: readCssVar(styles, "--bg-muted", isLight ? "#f1f4f9" : "#181d27"),
    borderSubtle: readCssVar(
      styles,
      "--border-subtle",
      isLight ? "rgba(15, 23, 42, 0.07)" : "rgba(255, 255, 255, 0.07)",
    ),
    borderDefault: readCssVar(
      styles,
      "--border-default",
      isLight ? "rgba(15, 23, 42, 0.12)" : "rgba(255, 255, 255, 0.11)",
    ),
    borderStrong: readCssVar(
      styles,
      "--border-strong",
      isLight ? "rgba(15, 23, 42, 0.22)" : "rgba(255, 255, 255, 0.20)",
    ),
    textPrimary: readCssVar(styles, "--text-primary", isLight ? "#0f172a" : "#f1f5f9"),
    textSecondary: readCssVar(styles, "--text-secondary", isLight ? "#475569" : "#94a3b8"),
    textMuted: readCssVar(styles, "--text-muted", "#64748b"),
    accent: readCssVar(styles, "--accent", isLight ? "#2563eb" : "#3b82f6"),
    success: readCssVar(styles, "--success", isLight ? "#059669" : "#10b981"),
    warning: readCssVar(styles, "--warning", isLight ? "#d97706" : "#f59e0b"),
    danger: readCssVar(styles, "--danger", isLight ? "#dc2626" : "#ef4444"),
    shadowMd: readCssVar(
      styles,
      "--shadow-md",
      isLight ? "0 8px 24px rgba(15, 23, 42, 0.10)" : "0 8px 24px rgba(0, 0, 0, 0.42)",
    ),
    fontUi: readCssVar(styles, "--font-ui", "system-ui, -apple-system, sans-serif"),
    fontMono: readCssVar(styles, "--font-code", "ui-monospace, SFMono-Regular, monospace"),
    series: isLight ? LIGHT_SERIES_PALETTE : DARK_SERIES_PALETTE,
    heatmapLevels: isLight ? LIGHT_HEATMAP_LEVELS : DARK_HEATMAP_LEVELS,
  };
}

export function useChartTheme(): ChartTheme {
  const [theme, setTheme] = useState<ChartTheme>(() => readChartTheme());

  useEffect(() => {
    const sync = () => setTheme(readChartTheme());
    sync();
    const observer = new MutationObserver(sync);
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme"],
    });
    return () => observer.disconnect();
  }, []);

  return theme;
}

export interface EChartProps {
  option: EChartsCoreOption | ((theme: ChartTheme) => EChartsCoreOption);
  className?: string;
  onMouseEnter?: MouseEventHandler<HTMLDivElement>;
  onMouseLeave?: MouseEventHandler<HTMLDivElement>;
}

export function EChart({ option, className, onMouseEnter, onMouseLeave }: EChartProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const theme = useChartTheme();

  useEffect(() => {
    const node = containerRef.current;
    if (!node) return;
    const instance: ECharts = init(node, undefined, { renderer: "canvas" });
    let frame = 0;

    const handleResize = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        if (node.clientWidth > 0 && node.clientHeight > 0 && !instance.isDisposed()) {
          instance.resize();
        }
      });
    };

    const observer = new ResizeObserver(handleResize);
    observer.observe(node);

    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
      instance.dispose();
    };
  }, []);

  useEffect(() => {
    const node = containerRef.current;
    if (!node) return;
    const instance = getInstanceByDom(node);
    if (!instance || instance.isDisposed()) return;
    const resolved = typeof option === "function" ? option(theme) : option;
    const baseTextStyle = {
      color: theme.textSecondary,
      fontFamily: theme.fontUi,
    };
    const mergedOption: EChartsCoreOption = {
      backgroundColor: "transparent",
      ...resolved,
      textStyle: {
        ...baseTextStyle,
        ...(typeof resolved.textStyle === "object" && resolved.textStyle !== null
          ? resolved.textStyle
          : {}),
      },
    };
    instance.setOption(mergedOption, { notMerge: true });
  }, [option, theme]);

  return (
    <div
      ref={containerRef}
      className={cn("h-full w-full min-h-0 min-w-0", className)}
      onMouseEnter={onMouseEnter}
      onMouseLeave={onMouseLeave}
    />
  );
}
