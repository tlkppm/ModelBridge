import type { EChartsCoreOption } from "echarts/core";
import { useMemo } from "react";
import { CalendarDays } from "lucide-react";
import { SectionCard } from "../../../components/ui";
import { useI18n } from "../../../i18n/store";
import { cn } from "../../../shared/lib/cn";
import { formatCompactInteger } from "../../../shared/utils/numberFormat";
import { EChart, useChartTheme } from "./EChart";

export type ContributionDay = {
  date: string;
  tokens: number;
};

export type CalendarYearOption = "rolling" | number;

export interface ContributionCalendarChartProps {
  data: ContributionDay[];
  selectedYear: CalendarYearOption;
  availableYears: number[];
  onYearChange: (year: CalendarYearOption) => void;
  loading?: boolean;
}

type HeatmapTooltipParam = {
  value?: [string, number, number];
};

function computeLevelThresholds(values: number[]): [number, number, number] | null {
  const nonZero = values.filter((value) => value > 0).sort((left, right) => left - right);
  if (nonZero.length < 4) return null;
  const first = nonZero[0];
  const last = nonZero[nonZero.length - 1];
  if (first === last) return null;
  const at = (ratio: number) => nonZero[Math.min(nonZero.length - 1, Math.floor(nonZero.length * ratio))];
  return [at(0.25), at(0.5), at(0.75)];
}

function resolveLevel(
  tokens: number,
  maximum: number,
  thresholds: [number, number, number] | null,
): number {
  if (tokens <= 0) return 0;
  if (thresholds) {
    if (tokens <= thresholds[0]) return 1;
    if (tokens <= thresholds[1]) return 2;
    if (tokens <= thresholds[2]) return 3;
    return 4;
  }
  return Math.max(1, Math.min(4, Math.ceil((tokens / Math.max(1, maximum)) * 4)));
}

export function ContributionCalendarChart({
  data,
  selectedYear,
  availableYears,
  onYearChange,
  loading = false,
}: ContributionCalendarChartProps) {
  const { locale } = useI18n();
  const theme = useChartTheme();
  const tokenFormatter = useMemo(() => new Intl.NumberFormat(locale), [locale]);

  const monthNames = useMemo(() => {
    const formatter = new Intl.DateTimeFormat(locale, { month: "short", timeZone: "UTC" });
    return Array.from({ length: 12 }, (_, month) =>
      formatter.format(new Date(Date.UTC(2024, month, 1))),
    );
  }, [locale]);

  const dayNames = useMemo(() => {
    const formatter = new Intl.DateTimeFormat(locale, { weekday: "narrow", timeZone: "UTC" });
    return Array.from({ length: 7 }, (_, day) =>
      formatter.format(new Date(Date.UTC(2024, 0, 7 + day))),
    );
  }, [locale]);

  const stats = useMemo(() => {
    let activeDays = 0;
    let totalTokens = 0;
    let peakTokens = 0;
    for (const day of data) {
      if (day.tokens > 0) {
        activeDays += 1;
        totalTokens += day.tokens;
        if (day.tokens > peakTokens) peakTokens = day.tokens;
      }
    }
    return { activeDays, totalTokens, peakTokens };
  }, [data]);

  const heatmapPoints = useMemo(() => {
    const thresholds = computeLevelThresholds(data.map((day) => day.tokens));
    return data.map((day) => [
      day.date,
      day.tokens,
      resolveLevel(day.tokens, stats.peakTokens, thresholds),
    ] as [string, number, number]);
  }, [data, stats.peakTokens]);

  const calendarRange = useMemo<[string, string] | null>(() => {
    if (data.length === 0) return null;
    return [data[0].date, data[data.length - 1].date];
  }, [data]);

  const option = useMemo<EChartsCoreOption>(() => {
    if (!calendarRange) return {};
    return {
      animationDuration: 280,
      tooltip: {
        trigger: "item",
        confine: true,
        backgroundColor: theme.elevated,
        borderColor: theme.borderDefault,
        borderWidth: 1,
        padding: [8, 11],
        textStyle: {
          color: theme.textPrimary,
          fontFamily: theme.fontUi,
          fontSize: 12,
        },
        extraCssText: `border-radius: 10px; box-shadow: ${theme.shadowMd}; line-height: 1.5;`,
        formatter: (params: unknown) => {
          const value = (params as HeatmapTooltipParam)?.value;
          if (!value) return "";
          const [date, tokens] = value;
          return [
            `<div style="font-weight:600;color:${theme.textPrimary};font-variant-numeric:tabular-nums">${date}</div>`,
            `<div style="color:${theme.textSecondary};font-variant-numeric:tabular-nums">${t("Token 用量：{tokens}", { tokens: tokenFormatter.format(tokens) })}</div>`,
          ].join("");
        },
      },
      visualMap: {
        type: "piecewise",
        show: false,
        dimension: 2,
        pieces: theme.heatmapLevels.map((color, level) => ({ value: level, color })),
      },
      calendar: {
        range: calendarRange,
        cellSize: ["auto", 13],
        left: 34,
        right: 8,
        top: 24,
        bottom: 6,
        splitLine: { show: false },
        itemStyle: {
          color: "transparent",
          borderWidth: 0,
        },
        yearLabel: { show: false },
        monthLabel: {
          nameMap: monthNames,
          color: theme.textMuted,
          fontSize: 11,
          fontFamily: theme.fontUi,
          margin: 8,
        },
        dayLabel: {
          firstDay: 1,
          nameMap: dayNames,
          color: theme.textMuted,
          fontSize: 10,
          fontFamily: theme.fontUi,
          margin: 8,
        },
      },
      series: [
        {
          type: "heatmap",
          coordinateSystem: "calendar",
          data: heatmapPoints,
          itemStyle: {
            borderRadius: 3,
            borderColor: theme.surface,
            borderWidth: 2.5,
          },
          emphasis: {
            itemStyle: {
              borderColor: theme.accent,
              borderWidth: 1.5,
            },
          },
        },
      ],
    };
  }, [calendarRange, dayNames, heatmapPoints, monthNames, theme, tokenFormatter]);

  const title =
    selectedYear === "rolling"
      ? t("过去一年的 Token 用量")
      : t("{year} 年活跃热力图", { year: String(selectedYear) });

  const description =
    stats.activeDays > 0
      ? t("活跃 {days} 天，总计 {tokens} Token，单日峰值 {peak}", {
          days: stats.activeDays,
          tokens: formatCompactInteger(stats.totalTokens),
          peak: formatCompactInteger(stats.peakTokens),
        })
      : t("暂无数据");

  return (
    <SectionCard
      title={title}
      description={description}
      icon={<CalendarDays className="h-4 w-4" />}
      action={
        <div
          className="inline-flex items-center gap-0.5 rounded-lg border border-border-default bg-muted p-0.5"
          role="group"
          aria-label={t("选择年份")}
        >
          <button
            type="button"
            aria-pressed={selectedYear === "rolling"}
            onClick={() => onYearChange("rolling")}
            className={cn(
              "rounded-md border px-2.5 py-1 text-xs font-medium transition-colors outline-none focus-visible:ring-2 focus-visible:ring-accent/40",
              selectedYear === "rolling"
                ? "border-border-default bg-elevated text-primary shadow-[var(--shadow-sm)]"
                : "border-transparent text-secondary hover:text-primary",
            )}
          >
            {t("近一年")}
          </button>
          {availableYears.map((year) => (
            <button
              key={year}
              type="button"
              aria-pressed={selectedYear === year}
              onClick={() => onYearChange(year)}
              className={cn(
                "rounded-md border px-2.5 py-1 text-xs font-medium tabular-nums transition-colors outline-none focus-visible:ring-2 focus-visible:ring-accent/40",
                selectedYear === year
                  ? "border-border-default bg-elevated text-primary shadow-[var(--shadow-sm)]"
                  : "border-transparent text-secondary hover:text-primary",
              )}
            >
              {year}
            </button>
          ))}
        </div>
      }
      contentClassName="pt-4 pb-3.5"
    >
      <div
        className={cn(
          "h-[138px] w-full transition-opacity duration-150",
          loading && "opacity-65",
        )}
        role="img"
        aria-label={t("过去一年的 Token 用量日历")}
      >
        {calendarRange ? (
          <EChart option={option} className="h-full w-full" />
        ) : (
          <div className="flex h-full items-center justify-center text-xs text-subtle">
            {t("暂无数据")}
          </div>
        )}
      </div>

      <div className="mt-2 flex flex-wrap items-center justify-between gap-2 text-[11px] text-subtle">
        <span>
          {selectedYear === "rolling"
            ? t("过去一年的 Token 用量日历")
            : t("{year} 年每日 Token 用量", { year: String(selectedYear) })}
        </span>
        <div className="flex items-center gap-1.5">
          <span>{t("少")}</span>
          <div className="flex items-center gap-1" aria-hidden="true">
            {theme.heatmapLevels.map((color, index) => (
              <span
                key={index}
                className="h-2.5 w-2.5 rounded-[2.5px] border border-border-subtle"
                style={{ backgroundColor: color }}
              />
            ))}
          </div>
          <span>{t("多")}</span>
        </div>
      </div>
    </SectionCard>
  );
}
