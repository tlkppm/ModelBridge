import { useEffect, useRef, useState } from "react";
import { Activity, ChevronDown, CircleDollarSign, Coins, Gauge, Info } from "lucide-react";
import {
  Badge,
  Card,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Tooltip,
} from "../../../components/ui";
import { cn } from "../../../shared/lib/cn";
import { useAppStore } from "../../../shared/store/appStore";
import { formatCompactInteger, formatInteger } from "../../../shared/utils/numberFormat";
import { useChartTheme } from "../charts/EChart";
import { CacheHitRateChart } from "./CacheHitRateChart";

export type HomeMetricsData = {
  llmCalls: number;
  successfulCalls: number;
  failedCalls: number;
  tokenUsage: number;
  promptTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  estimatedCostUsd?: number;
  inputCostUsd?: number;
  outputCostUsd?: number;
  cacheReadCostUsd?: number;
  cacheWriteCostUsd?: number;
  pricingSource?: string;
};

function formatMetricValue(value: number) {
  const full = formatInteger(value);
  const compact = formatCompactInteger(value);
  return full === compact ? full : `${full} (${compact})`;
}

function formatRate(value: number | null) {
  return value === null ? t("暂无数据") : `${(Math.max(0, Math.min(1, value)) * 100).toFixed(2)}%`;
}

function calculateRate(numerator: number, denominator: number) {
  return denominator > 0 ? numerator / denominator : null;
}

function priceTokens(tokens: number, pricePerMillion: number) {
  return (tokens / 1_000_000) * pricePerMillion;
}

function formatUSD(value: number) {
  return `$${value.toFixed(2)}`;
}

function MetricTooltipIcon({ lines }: { lines: string[] }) {
  return (
    <Tooltip
      side="top"
      align="end"
      className="max-w-[300px]"
      content={
        <div className="space-y-1 whitespace-pre-line text-[11px] leading-relaxed text-primary tabular-nums">
          {lines.map((line, index) =>
            line === "" ? (
              <div key={index} className="my-1 border-t border-border-subtle" />
            ) : (
              <div key={index}>{line}</div>
            ),
          )}
        </div>
      }
    >
      <button
        type="button"
        aria-label={t("查看说明")}
        className="inline-flex h-6 w-6 items-center justify-center rounded-md text-subtle transition-colors hover:bg-hover hover:text-primary outline-none focus-visible:ring-2 focus-visible:ring-accent/40"
      >
        <Info className="h-3.5 w-3.5" />
      </button>
    </Tooltip>
  );
}

export function HomeMetrics({
  data,
  refreshVersion = 0,
  loading = false,
}: {
  data: HomeMetricsData;
  refreshVersion?: number;
  loading?: boolean;
}) {
  const { pricing } = useAppStore();
  const theme = useChartTheme();
  const [costPinned, setCostPinned] = useState(false);
  const [costHovered, setCostHovered] = useState(false);
  const closeTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (closeTimerRef.current !== null) window.clearTimeout(closeTimerRef.current);
    };
  }, []);

  const openCostHover = () => {
    if (closeTimerRef.current !== null) {
      window.clearTimeout(closeTimerRef.current);
      closeTimerRef.current = null;
    }
    setCostHovered(true);
  };

  const scheduleCostHoverClose = () => {
    if (closeTimerRef.current !== null) window.clearTimeout(closeTimerRef.current);
    closeTimerRef.current = window.setTimeout(() => {
      setCostHovered(false);
      closeTimerRef.current = null;
    }, 120);
  };

  const inputTokens = Math.max(0, data.promptTokens - data.cacheReadTokens - data.cacheWriteTokens);
  const outputTokens = Math.max(0, data.tokenUsage - data.promptTokens);
  const cacheTotalTokens = data.cacheReadTokens + data.cacheWriteTokens;
  const defaultCacheHitRate = calculateRate(data.cacheReadTokens, data.cacheReadTokens + inputTokens);
  const cacheReuseRate = calculateRate(
    data.cacheReadTokens,
    data.cacheReadTokens + data.cacheWriteTokens + inputTokens,
  );
  const successfulCallRate = calculateRate(data.successfulCalls, data.llmCalls);

  const hasServerCost =
    data.estimatedCostUsd !== undefined &&
    data.inputCostUsd !== undefined &&
    data.outputCostUsd !== undefined &&
    data.cacheReadCostUsd !== undefined &&
    data.cacheWriteCostUsd !== undefined;
  const usesOfficialPricing =
    hasServerCost && Boolean(data.pricingSource) && data.pricingSource !== "fallback";
  const costs = hasServerCost
    ? {
        input: data.inputCostUsd ?? 0,
        output: data.outputCostUsd ?? 0,
        cacheRead: data.cacheReadCostUsd ?? 0,
        cacheWrite: data.cacheWriteCostUsd ?? 0,
      }
    : {
        input: priceTokens(inputTokens, pricing.input_per_million),
        output: priceTokens(outputTokens, pricing.output_per_million),
        cacheRead: priceTokens(data.cacheReadTokens, pricing.cache_read_per_million),
        cacheWrite: priceTokens(data.cacheWriteTokens, pricing.cache_write_per_million),
      };
  const totalCost = hasServerCost
    ? (data.estimatedCostUsd ?? costs.input + costs.output + costs.cacheRead + costs.cacheWrite)
    : costs.input + costs.output + costs.cacheRead + costs.cacheWrite;
  const cacheCost = costs.cacheRead + costs.cacheWrite;

  const callsTooltipLines = [
    t("按历史 LLM 调用记录汇总，进行中的调用不计入。"),
    "",
    t("总调用：{count}", { count: formatMetricValue(data.llmCalls) }),
    t("成功调用：{count}", { count: formatMetricValue(data.successfulCalls) }),
    t("异常调用：{count}", { count: formatMetricValue(data.failedCalls) }),
    t("成功占比：{rate}", { rate: formatRate(successfulCallRate) }),
  ];

  const tokensTooltipLines = [
    t("总请求 Token 包含提示词和模型输出。"),
    "",
    t("总请求：{tokens}", { tokens: formatMetricValue(data.tokenUsage) }),
    t("提示词：{tokens}", { tokens: formatMetricValue(data.promptTokens) }),
    t("输出推算：{tokens}", { tokens: formatMetricValue(outputTokens) }),
    t("非缓存输入：{tokens}", { tokens: formatMetricValue(inputTokens) }),
    t("缓存读取：{tokens}", { tokens: formatMetricValue(data.cacheReadTokens) }),
    t("缓存写入：{tokens}", { tokens: formatMetricValue(data.cacheWriteTokens) }),
    "",
    t("缓存读写已计入提示词侧统计。"),
  ];

  const cacheTooltipLines = [
    t("当前：{rate}", { rate: formatRate(defaultCacheHitRate) }),
    t("公式：缓存读取 /（缓存读取 + 非缓存输入）"),
    t("默认 {defaultRate} / 计入创建 {reuseRate}", {
      defaultRate: formatRate(defaultCacheHitRate),
      reuseRate: formatRate(cacheReuseRate),
    }),
  ];

  const costFormulaRows = usesOfficialPricing
    ? [
        {
          key: "input",
          color: theme.series.input,
          text: t("普通输入：{tokens} = {cost}", {
            tokens: formatMetricValue(inputTokens),
            cost: formatUSD(costs.input),
          }),
        },
        {
          key: "output",
          color: theme.series.output,
          text: t("模型输出：{tokens} = {cost}", {
            tokens: formatMetricValue(outputTokens),
            cost: formatUSD(costs.output),
          }),
        },
        {
          key: "cacheRead",
          color: theme.series.cacheRead,
          text: t("缓存读取：{tokens} = {cost}", {
            tokens: formatMetricValue(data.cacheReadTokens),
            cost: formatUSD(costs.cacheRead),
          }),
        },
        {
          key: "cacheWrite",
          color: theme.series.cacheWrite,
          text: t("缓存写入：{tokens} = {cost}", {
            tokens: formatMetricValue(data.cacheWriteTokens),
            cost: formatUSD(costs.cacheWrite),
          }),
        },
      ]
    : [
        {
          key: "input",
          color: theme.series.input,
          text: t("普通输入：{tokens} × ${price}/1M = {cost}", {
            tokens: formatMetricValue(inputTokens),
            price: pricing.input_per_million,
            cost: formatUSD(costs.input),
          }),
        },
        {
          key: "output",
          color: theme.series.output,
          text: t("模型输出：{tokens} × ${price}/1M = {cost}", {
            tokens: formatMetricValue(outputTokens),
            price: pricing.output_per_million,
            cost: formatUSD(costs.output),
          }),
        },
        {
          key: "cacheRead",
          color: theme.series.cacheRead,
          text: t("缓存读取：{tokens} × ${price}/1M = {cost}", {
            tokens: formatMetricValue(data.cacheReadTokens),
            price: pricing.cache_read_per_million,
            cost: formatUSD(costs.cacheRead),
          }),
        },
        {
          key: "cacheWrite",
          color: theme.series.cacheWrite,
          text: t("缓存写入：{tokens} × ${price}/1M = {cost}", {
            tokens: formatMetricValue(data.cacheWriteTokens),
            price: pricing.cache_write_per_million,
            cost: formatUSD(costs.cacheWrite),
          }),
        },
      ];

  const costSummaryTitle = usesOfficialPricing
    ? data.pricingSource === "mixed"
      ? t("按各模型上游官方定价汇总（未命中回退兜底单价）。")
      : t("按各模型上游官方定价汇总（{source}）。", { source: data.pricingSource ?? "models.dev" })
    : t("按配置的 Token 价格估算。");

  const tokenBarTotal = inputTokens + data.cacheReadTokens + data.cacheWriteTokens + outputTokens;
  const tokenSegments = [
    { key: "input", value: inputTokens, color: theme.series.input },
    { key: "cacheRead", value: data.cacheReadTokens, color: theme.series.cacheRead },
    { key: "cacheWrite", value: data.cacheWriteTokens, color: theme.series.cacheWrite },
    { key: "output", value: outputTokens, color: theme.series.output },
  ];

  const costPopoverOpen = costPinned || costHovered;

  return (
    <section
      aria-label={t("调用统计")}
      className={cn(
        "grid grid-cols-1 gap-4 sm:grid-cols-2 xl:grid-cols-4 transition-opacity duration-150",
        loading && "opacity-75",
      )}
    >
      <Card className="flex flex-col justify-between gap-3.5 p-5 transition-shadow hover:shadow-[var(--fabric-edge),var(--shadow-sm)]">
        <div className="flex items-center justify-between gap-2">
          <div className="flex min-w-0 items-center gap-2.5">
            <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-[10px] bg-[var(--fabric-raised)] text-primary shadow-[var(--fabric-edge)]">
              <Activity className="h-4 w-4" />
            </span>
            <span className="truncate text-[13px] font-medium text-secondary">{t("LLM 调用")}</span>
          </div>
          <MetricTooltipIcon lines={callsTooltipLines} />
        </div>

        <div className="flex items-baseline justify-between gap-2">
          <div
            className="text-[28px] font-semibold leading-none tracking-tight text-primary tabular-nums"
            title={formatInteger(data.llmCalls)}
          >
            {formatCompactInteger(data.llmCalls)}
          </div>
          {successfulCallRate !== null && (
            <Badge variant={data.failedCalls > 0 ? "warning" : "success"} size="sm">
              {formatRate(successfulCallRate)}
            </Badge>
          )}
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-border-subtle pt-3 text-xs text-secondary tabular-nums">
          <span>
            {t("成功 {successful} / 异常 {failed}", {
              successful: formatCompactInteger(data.successfulCalls),
              failed: formatCompactInteger(data.failedCalls),
            })}
          </span>
          {data.failedCalls > 0 && (
            <span className="font-medium text-danger">
              {formatCompactInteger(data.failedCalls)} {t("异常")}
            </span>
          )}
        </div>
      </Card>

      <Card className="flex flex-col justify-between gap-3.5 p-5 transition-shadow hover:shadow-[var(--fabric-edge),var(--shadow-sm)]">
        <div className="flex items-center justify-between gap-2">
          <div className="flex min-w-0 items-center gap-2.5">
            <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-[10px] bg-[var(--fabric-raised)] text-primary shadow-[var(--fabric-edge)]">
              <Coins className="h-4 w-4" />
            </span>
            <span className="truncate text-[13px] font-medium text-secondary">{t("Token 消耗")}</span>
          </div>
          <MetricTooltipIcon lines={tokensTooltipLines} />
        </div>

        <div className="space-y-2.5">
          <div
            className="text-[28px] font-semibold leading-none tracking-tight text-primary tabular-nums"
            title={formatInteger(data.tokenUsage)}
          >
            {formatCompactInteger(data.tokenUsage)}
          </div>
          <div className="flex h-1.5 w-full overflow-hidden rounded-full bg-muted">
            {tokenBarTotal > 0 &&
              tokenSegments.map((segment) =>
                segment.value > 0 ? (
                  <div
                    key={segment.key}
                    style={{
                      width: `${(segment.value / tokenBarTotal) * 100}%`,
                      backgroundColor: segment.color,
                    }}
                    className="h-full first:rounded-l-full last:rounded-r-full"
                  />
                ) : null,
              )}
          </div>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 border-t border-border-subtle pt-3 text-xs text-secondary tabular-nums">
          <span title={formatInteger(inputTokens)}>
            {t("输入")} {formatCompactInteger(inputTokens)}
          </span>
          <span title={formatInteger(outputTokens)}>
            {t("输出")} {formatCompactInteger(outputTokens)}
          </span>
          <span title={formatInteger(cacheTotalTokens)}>
            {t("缓存")} {formatCompactInteger(cacheTotalTokens)}
          </span>
        </div>
      </Card>

      <Card className="flex flex-col justify-between gap-3.5 p-5 transition-shadow hover:shadow-[var(--fabric-edge),var(--shadow-sm)]">
        <div className="flex items-center justify-between gap-2">
          <div className="flex min-w-0 items-center gap-2.5">
            <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-[10px] bg-warning-soft text-warning">
              <CircleDollarSign className="h-4 w-4" />
            </span>
            <span className="truncate text-[13px] font-medium text-secondary">{t("价值估算")}</span>
          </div>
          <Popover
            manual
            align="end"
            sideOffset={8}
            open={costPopoverOpen}
            onOpenChange={(next) => {
              if (!next) {
                setCostPinned(false);
                setCostHovered(false);
              }
            }}
          >
            <PopoverTrigger asChild>
              <button
                type="button"
                aria-label={t("查看费用明细")}
                aria-expanded={costPopoverOpen}
                onClick={() => setCostPinned((prev) => !prev)}
                onMouseEnter={openCostHover}
                onMouseLeave={scheduleCostHoverClose}
                className={cn(
                  "inline-flex h-6.5 items-center gap-1 rounded-[10px] px-2 text-xs font-medium transition-colors outline-none",
                  costPopoverOpen
                    ? "bg-[var(--fabric-selected)] text-[var(--fabric-on-selected)]"
                    : "text-secondary hover:bg-[var(--fabric-raised)] hover:text-primary",
                )}
              >
                <span>{t("明细")}</span>
                <ChevronDown
                  className={cn("h-3 w-3 transition-transform", costPopoverOpen && "rotate-180")}
                />
              </button>
            </PopoverTrigger>
            <PopoverContent
              preserveInputFocus
              onMouseEnter={openCostHover}
              onMouseLeave={scheduleCostHoverClose}
              className="w-[340px] max-w-[calc(100vw-32px)] space-y-2.5 p-3.5"
            >
              <div className="space-y-0.5">
                <div className="text-xs font-semibold text-primary">
                  {costSummaryTitle}
                </div>
                <div className="text-xs text-secondary">
                  {t("缓存统计策略：默认口径（{rate}）", {
                    rate: formatRate(defaultCacheHitRate),
                  })}
                </div>
              </div>
              <div className="space-y-1.5 border-y border-border-subtle py-2.5 text-xs text-primary tabular-nums">
                {costFormulaRows.map((row) => (
                  <div key={row.key} className="flex items-start gap-2 leading-relaxed">
                    <span
                      className="mt-1.5 h-2 w-2 shrink-0 rounded-full"
                      style={{ backgroundColor: row.color }}
                    />
                    <span className="min-w-0 flex-1 break-words">{row.text}</span>
                  </div>
                ))}
              </div>
              <div className="flex items-center justify-between text-xs font-semibold text-primary tabular-nums">
                <span>{t("合计：{cost}", { cost: formatUSD(totalCost) })}</span>
                <span className="font-normal text-xs text-secondary">
                  {t("缓存读写 {cost}", { cost: formatUSD(cacheCost) })}
                </span>
              </div>
            </PopoverContent>
          </Popover>
        </div>

        <div
          className="text-[28px] font-semibold leading-none tracking-tight text-primary tabular-nums"
          title={formatUSD(totalCost)}
        >
          {formatUSD(totalCost)}
        </div>

        <div className="flex items-center justify-between gap-2 border-t border-border-subtle pt-3 text-xs text-secondary tabular-nums">
          <span>{t("缓存读写 {cost}", { cost: formatUSD(cacheCost) })}</span>
          <span className="text-xs text-subtle">
            {t("提示词 {tokens}", { tokens: formatCompactInteger(data.promptTokens) })}
          </span>
        </div>
      </Card>

      <Card className="flex flex-col justify-between gap-2.5 p-5 transition-shadow hover:shadow-[var(--fabric-edge),var(--shadow-sm)]">
        <div className="flex items-center justify-between gap-2">
          <div className="flex min-w-0 items-center gap-2.5">
            <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-[10px] bg-success-soft text-success">
              <Gauge className="h-4 w-4" />
            </span>
            <span className="truncate text-[13px] font-medium text-secondary">{t("缓存命中率")}</span>
          </div>
          <MetricTooltipIcon lines={cacheTooltipLines} />
        </div>

        <div className="flex items-center justify-between gap-3">
          <div className="min-w-0 flex-1 space-y-1.5">
            <div className="text-[24px] font-semibold leading-none tracking-tight text-primary tabular-nums">
              {formatRate(defaultCacheHitRate)}
            </div>
            <div className="truncate text-xs text-secondary tabular-nums">
              {t("默认 {defaultRate} / 计入创建 {reuseRate}", {
                defaultRate: formatRate(defaultCacheHitRate),
                reuseRate: formatRate(cacheReuseRate),
              })}
            </div>
            <div className="truncate text-xs text-subtle tabular-nums">
              {t("缓存读取：{tokens}", { tokens: formatCompactInteger(data.cacheReadTokens) })}
            </div>
          </div>
          <CacheHitRateChart rate={defaultCacheHitRate} animationKey={refreshVersion} />
        </div>
      </Card>
    </section>
  );
}
