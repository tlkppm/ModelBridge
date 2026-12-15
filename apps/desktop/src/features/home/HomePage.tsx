import { useEffect, useMemo, useState } from "react";
import { X } from "lucide-react";
import { Badge, type ModelSelectOption } from "../../components/ui";
import { useI18n } from "../../i18n/store";
import { api, pluginText, type Overview } from "../../shared/api";
import { appStore, useAppStore } from "../../shared/store/appStore";
import { modelProviderName } from "../../shared/utils/modelProvider";
import { formatTimeInput, parseTimeInput } from "../../shared/utils/parseTimeInput";
import { PageShell } from "../../shell/PageShell";
import {
  ContributionCalendarChart,
  type CalendarYearOption,
  type ContributionDay,
} from "./charts/ContributionCalendarChart";
import { DailyTokenUsageChart, type DailyTokenUsage } from "./charts/DailyTokenUsageChart";
import { HomeMetrics } from "./metrics/HomeMetrics";
import { OverviewBreakdown } from "./OverviewBreakdown";
import { ProviderQuotaPoolCard } from "./ProviderQuotaPoolCard";
import {
  OverviewTimeRangeFilter,
  type OverviewRangePreset,
  type QuickDurationPreset,
} from "./overview/OverviewTimeRangeFilter";

type TimeRange = { startMs: number; endMs: number };

const CALENDAR_DAYS = 365;
const MINUTE_MS = 60_000;
const HOUR_MS = 60 * MINUTE_MS;
const DAY_MS = 24 * HOUR_MS;
const MIN_ALL_SERIES_BUCKETS = 30;

function presetRange(
  preset: Exclude<OverviewRangePreset, "custom" | "all">,
  nowMs: number,
): TimeRange {
  if (preset === "24h") return { startMs: nowMs - DAY_MS, endMs: nowMs };
  if (preset === "7d") return { startMs: nowMs - 7 * DAY_MS, endMs: nowMs };
  return { startMs: nowMs - 30 * DAY_MS, endMs: nowMs };
}

function quickDurationRange(preset: QuickDurationPreset, now = new Date()): TimeRange {
  const endMs = now.getTime();
  if (preset === "today") {
    const start = new Date(now);
    start.setHours(0, 0, 0, 0);
    return { startMs: start.getTime(), endMs };
  }
  const durationMs =
    preset === "10m" ? 10 * MINUTE_MS : preset === "1h" ? HOUR_MS : 4 * HOUR_MS;
  return { startMs: endMs - durationMs, endMs };
}

function buildContributionDays(
  overview: Overview,
  selectedYear: CalendarYearOption,
  endMs: number,
): ContributionDay[] {
  const tokensByDate = new Map<string, number>();
  for (const bucket of overview.token_usage_series) {
    const date = new Date(bucket.bucket_start_ms).toISOString().slice(0, 10);
    const tokens =
      bucket.input_tokens +
      bucket.cache_read_tokens +
      bucket.cache_write_tokens +
      bucket.output_tokens;
    tokensByDate.set(date, (tokensByDate.get(date) ?? 0) + tokens);
  }

  if (selectedYear === "rolling") {
    const lastDay = new Date(Math.max(0, endMs - 1));
    lastDay.setUTCHours(0, 0, 0, 0);
    const firstDayMs = lastDay.getTime() - (CALENDAR_DAYS - 1) * DAY_MS;
    return Array.from({ length: CALENDAR_DAYS }, (_, offset) => {
      const date = new Date(firstDayMs + offset * DAY_MS).toISOString().slice(0, 10);
      return { date, tokens: tokensByDate.get(date) ?? 0 };
    });
  }

  const startMs = Date.UTC(selectedYear, 0, 1, 0, 0, 0);
  const nextYearMs = Date.UTC(selectedYear + 1, 0, 1, 0, 0, 0);
  const totalDays = Math.round((nextYearMs - startMs) / DAY_MS);
  return Array.from({ length: totalDays }, (_, offset) => {
    const date = new Date(startMs + offset * DAY_MS).toISOString().slice(0, 10);
    return { date, tokens: tokensByDate.get(date) ?? 0 };
  });
}

function trimLeadingEmptyBuckets(series: DailyTokenUsage[]): DailyTokenUsage[] {
  if (series.length <= MIN_ALL_SERIES_BUCKETS) return series;
  const firstNonZeroIndex = series.findIndex(
    (bucket) =>
      bucket.inputTokens +
        bucket.cacheReadTokens +
        bucket.cacheWriteTokens +
        bucket.outputTokens >
      0,
  );
  if (firstNonZeroIndex === -1) return series.slice(-MIN_ALL_SERIES_BUCKETS);
  const maxStart = Math.max(0, series.length - MIN_ALL_SERIES_BUCKETS);
  return series.slice(Math.min(firstNonZeroIndex, maxStart));
}

function formatProviderHost(url: string): string {
  const trimmed = url.trim();
  if (!trimmed) return t("未知");
  try {
    return new URL(trimmed).hostname.toLowerCase() || trimmed;
  } catch {
    try {
      return new URL(`https://${trimmed}`).hostname.toLowerCase() || trimmed;
    } catch {
      return trimmed;
    }
  }
}

export function HomePage() {
  const { overview, models, plugins, calls } = useAppStore();
  const { locale } = useI18n();
  const [preset, setPreset] = useState<OverviewRangePreset>("30d");
  const [quick, setQuick] = useState<QuickDurationPreset | null>(null);
  const [customRange, setCustomRange] = useState<TimeRange | null>(null);
  const [customOpen, setCustomOpen] = useState(false);
  const [customStart, setCustomStart] = useState("");
  const [customEnd, setCustomEnd] = useState("");
  const [selectedModel, setSelectedModel] = useState("");
  const [selectedProvider, setSelectedProvider] = useState("");
  const [calendarYear, setCalendarYear] = useState<CalendarYearOption>("rolling");
  const [rangeOverview, setRangeOverview] = useState<Overview | null>(null);
  const [rangeBusy, setRangeBusy] = useState(false);
  const [calendarOverview, setCalendarOverview] = useState<Overview | null>(null);
  const [calendarBusy, setCalendarBusy] = useState(false);
  const [refreshVersion, setRefreshVersion] = useState(0);

  const nowAnchorMs = useMemo(
    () => Date.now(),
    [preset, customRange, overview, refreshVersion],
  );

  const selectedRange = useMemo<TimeRange | null>(() => {
    if (preset === "all") return null;
    if (preset === "custom") return customRange;
    return presetRange(preset, nowAnchorMs);
  }, [preset, customRange, nowAnchorMs]);

  const activeModelHashes = useMemo(() => {
    if (selectedModel) return [selectedModel];
    if (!selectedProvider) return [];
    const hashes = new Set<string>();
    for (const model of models) {
      if (model.base_url === selectedProvider) hashes.add(model.model_hash);
    }
    for (const call of calls) {
      if (call.provider_url === selectedProvider && call.model_hash) {
        hashes.add(call.model_hash);
      }
    }
    return [...hashes];
  }, [selectedModel, selectedProvider, models, calls]);

  const modelHashesKey = activeModelHashes.join(",");

  useEffect(() => {
    if (preset === "all" && activeModelHashes.length === 0) {
      setRangeOverview(null);
      setRangeBusy(false);
      return;
    }

    const requestFilter =
      preset === "all"
        ? {
            startMs: 0,
            endMs: nowAnchorMs,
            modelHashes: activeModelHashes,
            bucketMs: DAY_MS,
          }
        : selectedRange
          ? {
              startMs: selectedRange.startMs,
              endMs: selectedRange.endMs,
              modelHashes: activeModelHashes.length > 0 ? activeModelHashes : undefined,
            }
          : null;

    if (!requestFilter) return;

    let active = true;
    setRangeBusy(true);
    void api
      .overview(requestFilter)
      .then((next) => {
        if (active) setRangeOverview(next);
      })
      .catch(() => {})
      .finally(() => {
        if (active) setRangeBusy(false);
      });
    return () => {
      active = false;
    };
  }, [preset, selectedRange, modelHashesKey, nowAnchorMs, refreshVersion]);

  useEffect(() => {
    if (calendarYear === "rolling" && activeModelHashes.length === 0) {
      setCalendarOverview(null);
      setCalendarBusy(false);
      return;
    }

    const requestFilter =
      calendarYear === "rolling"
        ? {
            startMs: nowAnchorMs - CALENDAR_DAYS * DAY_MS,
            endMs: nowAnchorMs,
            modelHashes: activeModelHashes,
            bucketMs: DAY_MS,
          }
        : {
            startMs: Date.UTC(calendarYear, 0, 1, 0, 0, 0),
            endMs: Date.UTC(calendarYear + 1, 0, 1, 0, 0, 0),
            modelHashes: activeModelHashes.length > 0 ? activeModelHashes : undefined,
            bucketMs: DAY_MS,
          };

    let active = true;
    setCalendarBusy(true);
    void api
      .overview(requestFilter)
      .then((next) => {
        if (active) setCalendarOverview(next);
      })
      .catch(() => {})
      .finally(() => {
        if (active) setCalendarBusy(false);
      });
    return () => {
      active = false;
    };
  }, [calendarYear, modelHashesKey, nowAnchorMs, refreshVersion]);

  const filteredOverview = rangeOverview ?? overview;

  const timeFilteredCalls = useMemo(
    () =>
      selectedRange
        ? calls.filter(
            (call) =>
              call.created_at_ms >= selectedRange.startMs &&
              call.created_at_ms < selectedRange.endMs,
          )
        : calls,
    [calls, selectedRange],
  );

  const dailyTokenUsage = useMemo(() => {
    const raw: DailyTokenUsage[] = filteredOverview.token_usage_series.map((bucket) => ({
      bucketStartMs: bucket.bucket_start_ms,
      inputTokens: bucket.input_tokens,
      cacheReadTokens: bucket.cache_read_tokens,
      cacheWriteTokens: bucket.cache_write_tokens,
      outputTokens: bucket.output_tokens,
    }));
    return preset === "all" ? trimLeadingEmptyBuckets(raw) : raw;
  }, [filteredOverview.token_usage_series, preset]);

  const contributionSource = calendarOverview ?? overview;
  const contribution = useMemo(
    () => buildContributionDays(contributionSource, calendarYear, nowAnchorMs),
    [contributionSource, calendarYear, nowAnchorMs],
  );

  const availableYears = useMemo(() => {
    const currentYear = new Date(nowAnchorMs).getUTCFullYear();
    return [currentYear, currentYear - 1, currentYear - 2];
  }, [nowAnchorMs]);

  const metrics = {
    llmCalls: filteredOverview.metrics.llm_calls,
    successfulCalls: filteredOverview.metrics.successful_calls,
    failedCalls: filteredOverview.metrics.failed_calls,
    tokenUsage: filteredOverview.metrics.token_usage,
    promptTokens: filteredOverview.metrics.prompt_tokens,
    cacheReadTokens: filteredOverview.metrics.cache_read_tokens,
    cacheWriteTokens: filteredOverview.metrics.cache_write_tokens,
    estimatedCostUsd: filteredOverview.metrics.estimated_cost_usd,
    inputCostUsd: filteredOverview.metrics.input_cost_usd,
    outputCostUsd: filteredOverview.metrics.output_cost_usd,
    cacheReadCostUsd: filteredOverview.metrics.cache_read_cost_usd,
    cacheWriteCostUsd: filteredOverview.metrics.cache_write_cost_usd,
    pricingSource: filteredOverview.metrics.pricing_source,
  };

  const modelOptions = useMemo<ModelSelectOption[]>(
    () => [
      ...models.map((model) => ({
        value: model.model_hash,
        label: model.display_name,
        description: model.model_id,
        group: modelProviderName(model),
        modelId: model.model_id,
        baseUrl: model.base_url,
        type: model.type,
      })),
      ...plugins.flatMap((plugin) =>
        plugin.providers.flatMap((provider) =>
          provider.configured
            ? provider.models
                .filter((model) => model.enabled)
                .map((model) => ({
                  value: model.id,
                  label: model.displayName,
                  description: model.modelId,
                  group: pluginText(provider.displayName, locale) || model.pluginName,
                  modelId: model.modelId,
                }))
            : [],
        ),
      ),
    ],
    [models, plugins, locale],
  );

  const openCustom = (open: boolean) => {
    if (open && !customStart && !customEnd) {
      const now = new Date();
      setCustomEnd(formatTimeInput(now));
      setCustomStart(formatTimeInput(new Date(now.getTime() - HOUR_MS)));
    }
    setCustomOpen(open);
  };

  const applyCustom = () => {
    const startMs = parseTimeInput(customStart);
    const endMs = parseTimeInput(customEnd);
    if (startMs === null || endMs === null || startMs >= endMs) return;
    setCustomRange({ startMs, endMs });
    setQuick(null);
    setPreset("custom");
    setCustomOpen(false);
  };

  const selectQuick = (nextQuick: QuickDurationPreset) => {
    const range = quickDurationRange(nextQuick);
    setCustomStart(formatTimeInput(new Date(range.startMs)));
    setCustomEnd(formatTimeInput(new Date(range.endMs)));
    setCustomRange(range);
    setQuick(nextQuick);
    setPreset("custom");
    setCustomOpen(false);
  };

  const selectPreset = (value: Exclude<OverviewRangePreset, "custom">) => {
    setPreset(value);
    setQuick(null);
    setCustomOpen(false);
  };

  const handleModelChange = (modelHash: string) => {
    setSelectedModel(modelHash);
    if (modelHash) setSelectedProvider("");
  };

  const handleProviderChange = (providerUrl: string) => {
    setSelectedProvider(providerUrl);
    if (providerUrl) setSelectedModel("");
  };

  const clearFilters = () => {
    setSelectedModel("");
    setSelectedProvider("");
  };

  const refresh = async () => {
    await appStore.refresh();
    setRefreshVersion((version) => version + 1);
  };

  const customRangeBadge =
    preset === "custom" && customRange ? (
      <Badge variant="accent" size="sm">
        {formatTimeInput(new Date(customRange.startMs))} - {formatTimeInput(new Date(customRange.endMs))}
      </Badge>
    ) : undefined;

  const activeProviderBadge = selectedProvider ? (
    <button
      type="button"
      onClick={() => setSelectedProvider("")}
      className="inline-flex items-center gap-1 rounded-full border border-accent/25 bg-accent-soft px-2.5 py-0.5 text-xs font-medium text-accent transition-colors hover:bg-active"
    >
      <span>{t("供应商")}</span>
      <span>{formatProviderHost(selectedProvider)}</span>
      <X className="h-3 w-3" />
    </button>
  ) : undefined;

  return (
    <PageShell
      title={t("数据概览")}
      badge={
        customRangeBadge || activeProviderBadge ? (
          <div className="flex flex-wrap items-center gap-1.5">
            {customRangeBadge}
            {activeProviderBadge}
          </div>
        ) : undefined
      }
      showRefresh
      onRefresh={() => void refresh()}
      actions={
        <OverviewTimeRangeFilter
          value={preset}
          quick={quick}
          customOpen={customOpen}
          customStart={customStart}
          customEnd={customEnd}
          modelOptions={modelOptions}
          selectedModel={selectedModel}
          onSelect={selectPreset}
          onQuickSelect={selectQuick}
          onCustomOpenChange={openCustom}
          onCustomStartChange={setCustomStart}
          onCustomEndChange={setCustomEnd}
          onSelectedModelChange={handleModelChange}
          onCustomApply={applyCustom}
        />
      }
    >
      <div className="space-y-5">
        <HomeMetrics data={metrics} refreshVersion={refreshVersion} loading={rangeBusy} />
        <ProviderQuotaPoolCard refreshVersion={refreshVersion} />
        <DailyTokenUsageChart
          data={dailyTokenUsage}
          granularity={filteredOverview.token_usage_granularity}
          loading={rangeBusy}
        />
        <OverviewBreakdown
          calls={timeFilteredCalls}
          selectedModel={selectedModel}
          selectedProvider={selectedProvider}
          onSelectModel={handleModelChange}
          onSelectProvider={handleProviderChange}
          onOpenCall={(callId) => void appStore.openCallDetails(callId)}
          onClearFilters={clearFilters}
        />
        <ContributionCalendarChart
          data={contribution}
          selectedYear={calendarYear}
          availableYears={availableYears}
          onYearChange={setCalendarYear}
          loading={calendarBusy}
        />
      </div>
    </PageShell>
  );
}
