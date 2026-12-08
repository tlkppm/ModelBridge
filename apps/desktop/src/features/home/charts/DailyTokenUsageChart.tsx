import type { EChartsCoreOption } from "echarts/core";
import { useMemo, useState } from "react";
import { BarChart3 } from "lucide-react";
import { Badge, SectionCard } from "../../../components/ui";
import type { TokenUsageGranularity } from "../../../shared/api";
import { cn } from "../../../shared/lib/cn";
import { formatCompactInteger, formatInteger } from "../../../shared/utils/numberFormat";
import { EChart, useChartTheme } from "./EChart";

export type DailyTokenUsage = {
  bucketStartMs: number;
  inputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  outputTokens: number;
};

type SeriesKey = "input" | "cacheRead" | "cacheWrite" | "output";

type TooltipAxisItem = {
  dataIndex?: number;
};

const SERIES_ORDER: readonly SeriesKey[] = ["input", "cacheRead", "cacheWrite", "output"];

function pad(value: number) {
  return String(value).padStart(2, "0");
}

function formatDay(value: Date, includeYear: boolean) {
  const base = `${value.getUTCMonth() + 1}/${value.getUTCDate()}`;
  return includeYear ? `${value.getUTCFullYear()}/${base}` : base;
}

function formatAxisLabel(
  bucketStartMs: number,
  granularity: TokenUsageGranularity,
  bucketCount: number,
  multiYear: boolean,
) {
  const value = new Date(bucketStartMs);
  if (granularity === "minute") return `${pad(value.getHours())}:${pad(value.getMinutes())}`;
  if (granularity === "hour") {
    const hourText = `${pad(value.getHours())}:00`;
    return bucketCount > 26 ? `${value.getMonth() + 1}/${value.getDate()} ${hourText}` : hourText;
  }
  if (bucketCount <= 35) {
    const weekday = value.getUTCDay();
    if (weekday === 6) return t("周六");
    if (weekday === 0) return t("周日");
  }
  return formatDay(value, multiYear);
}

function formatTooltipTime(
  bucketStartMs: number,
  granularity: TokenUsageGranularity,
  multiYear: boolean,
) {
  const value = new Date(bucketStartMs);
  if (granularity === "day") return formatDay(value, multiYear);
  return `${value.getMonth() + 1}/${value.getDate()} ${pad(value.getHours())}:${pad(value.getMinutes())}`;
}

function seriesValue(bucket: DailyTokenUsage, key: SeriesKey): number {
  if (key === "input") return bucket.inputTokens;
  if (key === "cacheRead") return bucket.cacheReadTokens;
  if (key === "cacheWrite") return bucket.cacheWriteTokens;
  return bucket.outputTokens;
}

function colorSwatchHtml(color: string): string {
  return `<span style="display:inline-block;width:8px;height:8px;margin-right:6px;border-radius:2px;background-color:${color};vertical-align:middle"></span>`;
}

function granularityLabel(granularity: TokenUsageGranularity): string {
  if (granularity === "minute") return t("分钟粒度");
  if (granularity === "hour") return t("小时粒度");
  return t("按天统计");
}

export function DailyTokenUsageChart({
  data,
  granularity,
  loading = false,
}: {
  data: DailyTokenUsage[];
  granularity: TokenUsageGranularity;
  loading?: boolean;
}) {
  const theme = useChartTheme();
  const [visibleSeries, setVisibleSeries] = useState<Record<SeriesKey, boolean>>({
    input: true,
    cacheRead: true,
    cacheWrite: true,
    output: true,
  });

  const seriesMeta: Array<{ key: SeriesKey; label: string; color: string; total: number }> = useMemo(() => {
    let inputTotal = 0;
    let cacheReadTotal = 0;
    let cacheWriteTotal = 0;
    let outputTotal = 0;
    for (const bucket of data) {
      inputTotal += bucket.inputTokens;
      cacheReadTotal += bucket.cacheReadTokens;
      cacheWriteTotal += bucket.cacheWriteTokens;
      outputTotal += bucket.outputTokens;
    }
    return [
      { key: "input", label: t("输入（非缓存）"), color: theme.series.input, total: inputTotal },
      { key: "cacheRead", label: t("缓存输入"), color: theme.series.cacheRead, total: cacheReadTotal },
      { key: "cacheWrite", label: t("缓存写入"), color: theme.series.cacheWrite, total: cacheWriteTotal },
      { key: "output", label: t("模型输出"), color: theme.series.output, total: outputTotal },
    ];
  }, [data, theme.series]);

  const activeKeys = useMemo(
    () => SERIES_ORDER.filter((key) => visibleSeries[key]),
    [visibleSeries],
  );

  const toggleSeries = (key: SeriesKey) => {
    setVisibleSeries((prev) => ({ ...prev, [key]: !prev[key] }));
  };

  const multiYear = useMemo(() => {
    if (data.length < 2) return false;
    const firstYear = new Date(data[0].bucketStartMs).getUTCFullYear();
    const lastYear = new Date(data[data.length - 1].bucketStartMs).getUTCFullYear();
    return firstYear !== lastYear;
  }, [data]);

  const bucketTotals = useMemo(
    () =>
      data.map((bucket) =>
        activeKeys.reduce((sum, key) => sum + seriesValue(bucket, key), 0),
      ),
    [data, activeKeys],
  );

  const maximumTotal = useMemo(
    () => bucketTotals.reduce((maximum, value) => Math.max(maximum, value), 0),
    [bucketTotals],
  );

  const averageLevel = useMemo(() => {
    const nonZero = bucketTotals.filter((value) => value > 0);
    if (nonZero.length === 0) return 0;
    return nonZero.reduce((sum, value) => sum + value, 0) / nonZero.length;
  }, [bucketTotals]);

  const totalVisibleTokens = useMemo(
    () => bucketTotals.reduce((sum, value) => sum + value, 0),
    [bucketTotals],
  );

  const option = useMemo<EChartsCoreOption>(() => {
    const emptySlotColor = theme.isLight ? "rgba(15, 23, 42, 0.04)" : "rgba(148, 163, 184, 0.07)";
    const axisPointerShadow = theme.isLight
      ? "rgba(15, 23, 42, 0.05)"
      : "rgba(148, 163, 184, 0.08)";
    const axisMaximum = maximumTotal > 0 ? undefined : 100;
    const placeholderValue = maximumTotal > 0 ? maximumTotal : 100;
    const lastActiveKey = activeKeys[activeKeys.length - 1] ?? null;

    const topSeriesIndexPerBucket = data.map((bucket) => {
      for (let index = activeKeys.length - 1; index >= 0; index -= 1) {
        if (seriesValue(bucket, activeKeys[index]) > 0) return activeKeys[index];
      }
      return null;
    });

    const stackedSeries = activeKeys.map((key) => {
      const meta = seriesMeta.find((entry) => entry.key === key)!;
      const isLast = key === lastActiveKey;
      return {
        name: meta.label,
        type: "bar",
        stack: "tokens",
        barMaxWidth: 20,
        barGap: isLast ? "-100%" : undefined,
        emphasis: { focus: "series" },
        blur: { itemStyle: { opacity: 0.22 } },
        itemStyle: { color: meta.color },
        data: data.map((bucket, index) => {
          const value = seriesValue(bucket, key);
          const isTop = topSeriesIndexPerBucket[index] === key;
          return {
            value,
            itemStyle: {
              color: meta.color,
              borderColor: value > 0 ? theme.surface : "transparent",
              borderWidth: value > 0 ? 1.5 : 0,
              borderRadius: isTop ? [3, 3, 0, 0] : [0, 0, 0, 0],
            },
          };
        }),
        ...(isLast && averageLevel > 0
          ? {
              markLine: {
                silent: true,
                symbol: "none",
                lineStyle: {
                  color: theme.warning,
                  opacity: 0.65,
                  type: "dashed",
                  width: 1.5,
                },
                label: {
                  show: true,
                  position: "insideEndTop",
                  formatter: `${t("平均")} ${formatCompactInteger(averageLevel)}`,
                  color: theme.textPrimary,
                  backgroundColor: theme.elevated,
                  borderColor: theme.borderDefault,
                  borderWidth: 1,
                  borderRadius: 4,
                  padding: [2, 6],
                  fontSize: 11,
                  fontFamily: theme.fontUi,
                },
                data: [{ yAxis: averageLevel }],
              },
            }
          : {}),
      };
    });

    return {
      animationDuration: 360,
      animationEasing: "cubicOut",
      grid: { top: 14, right: 12, bottom: 28, left: 48, containLabel: false },
      tooltip: {
        trigger: "axis",
        confine: true,
        backgroundColor: theme.elevated,
        borderColor: theme.borderDefault,
        borderWidth: 1,
        padding: [10, 12],
        textStyle: {
          color: theme.textPrimary,
          fontFamily: theme.fontUi,
          fontSize: 12,
        },
        extraCssText: `border-radius: 10px; box-shadow: ${theme.shadowMd}; line-height: 1.6;`,
        axisPointer: {
          type: "shadow",
          shadowStyle: { color: axisPointerShadow },
        },
        formatter: (params: unknown) => {
          const items = Array.isArray(params) ? (params as TooltipAxisItem[]) : [];
          const dataIndex = items[0]?.dataIndex;
          if (dataIndex === undefined || !data[dataIndex]) return "";
          const bucket = data[dataIndex];
          const visibleTotal = bucketTotals[dataIndex] ?? 0;
          const header = `<div style="font-weight:600;margin-bottom:4px;color:${theme.textPrimary}">${formatTooltipTime(bucket.bucketStartMs, granularity, multiYear)}</div>`;
          const totalLine = `<div style="display:flex;justify-content:space-between;gap:16px;padding-bottom:4px;margin-bottom:4px;border-bottom:1px solid ${theme.borderSubtle};color:${theme.textSecondary}"><span>${t("总请求")}</span><strong style="color:${theme.textPrimary};font-variant-numeric:tabular-nums">${formatCompactInteger(visibleTotal)} (${formatInteger(visibleTotal)})</strong></div>`;
          const rows = activeKeys.map((key) => {
            const meta = seriesMeta.find((entry) => entry.key === key)!;
            const amount = seriesValue(bucket, key);
            return `<div style="display:flex;justify-content:space-between;gap:16px;align-items:center"><span>${colorSwatchHtml(meta.color)}${meta.label}</span><span style="font-variant-numeric:tabular-nums;color:${theme.textPrimary}">${formatCompactInteger(amount)}</span></div>`;
          });
          return `${header}${totalLine}${rows.join("")}`;
        },
      },
      xAxis: {
        type: "category",
        data: data.map(({ bucketStartMs }) => bucketStartMs),
        axisTick: { show: false },
        axisLine: { lineStyle: { color: theme.borderDefault, width: 1 } },
        axisLabel: {
          interval: "auto",
          hideOverlap: true,
          formatter: (_value: string, index: number) =>
            data[index]
              ? formatAxisLabel(data[index].bucketStartMs, granularity, data.length, multiYear)
              : "",
          color: theme.textMuted,
          fontSize: 11,
          fontFamily: theme.fontMono,
          margin: 10,
        },
      },
      yAxis: {
        type: "value",
        min: 0,
        max: axisMaximum,
        splitNumber: 4,
        axisLine: { show: false },
        axisTick: { show: false },
        splitLine: {
          lineStyle: {
            color: theme.borderSubtle,
            width: 1,
            type: "solid",
          },
        },
        axisLabel: {
          color: theme.textMuted,
          fontSize: 11,
          fontFamily: theme.fontMono,
          formatter: (value: number) => formatCompactInteger(value),
        },
      },
      series: [
        {
          name: t("无用量"),
          type: "bar",
          stack: "empty-placeholder",
          data: bucketTotals.map((total) => (total === 0 ? placeholderValue : 0)),
          barMaxWidth: 20,
          silent: true,
          z: 0,
          itemStyle: { color: emptySlotColor, borderRadius: [3, 3, 0, 0] },
          emphasis: { disabled: true },
        },
        ...stackedSeries,
      ],
    };
  }, [
    activeKeys,
    averageLevel,
    bucketTotals,
    data,
    granularity,
    maximumTotal,
    multiYear,
    seriesMeta,
    theme,
  ]);

  return (
    <SectionCard
      title={
        <span className="inline-flex items-center gap-2">
          <span>{t("Token 用量趋势")}</span>
          <Badge variant="neutral" size="sm">
            {granularityLabel(granularity)}
          </Badge>
        </span>
      }
      description={
        totalVisibleTokens > 0
          ? t("总计 {tokens} Token", { tokens: formatCompactInteger(totalVisibleTokens) })
          : t("暂无数据")
      }
      icon={<BarChart3 className="h-4 w-4" />}
      action={
        <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label={t("图例筛选")}>
          {seriesMeta.map((entry) => {
            const active = visibleSeries[entry.key];
            return (
              <button
                key={entry.key}
                type="button"
                aria-pressed={active}
                onClick={() => toggleSeries(entry.key)}
                className={cn(
                  "inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-xs transition-colors outline-none focus-visible:ring-2 focus-visible:ring-accent/40",
                  active
                    ? "border-border-default bg-muted/80 text-primary hover:border-border-strong"
                    : "border-border-subtle bg-transparent text-subtle opacity-55 hover:opacity-80",
                )}
              >
                <span
                  className="h-2.5 w-2.5 shrink-0 rounded-[3px]"
                  style={{ backgroundColor: entry.color }}
                />
                <span className={cn(!active && "line-through")}>{entry.label}</span>
                <span className="text-[11px] text-secondary tabular-nums">
                  {formatCompactInteger(entry.total)}
                </span>
              </button>
            );
          })}
        </div>
      }
      contentClassName="pt-4 pb-3"
    >
      <div
        className={cn(
          "relative h-[248px] w-full transition-opacity duration-150",
          loading && "opacity-65",
        )}
      >
        <EChart option={option} className="h-full w-full" />
        {data.length === 0 && (
          <div className="pointer-events-none absolute inset-0 flex items-center justify-center text-xs text-subtle">
            {t("暂无数据")}
          </div>
        )}
      </div>
    </SectionCard>
  );
}
