import { useMemo, useState } from "react";
import { Layers, MessageSquare, Server, X } from "lucide-react";
import {
  Badge,
  Button,
  DataTable,
  EmptyState,
  ModelLogo,
  SectionCard,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  type DataTableColumn,
} from "../../components/ui";
import type { LlmCall, TokenPricingSettings } from "../../shared/api";
import { useAppStore } from "../../shared/store/appStore";
import { formatCompactInteger, formatInteger } from "../../shared/utils/numberFormat";

type BreakdownTab = "model" | "provider" | "session";

interface BreakdownRow {
  key: string;
  label: string;
  subtitle: string | null;
  modelHash: string | null;
  modelId: string | null;
  providerUrl: string | null;
  requestType: string | null;
  route: string | null;
  latestCallId: string;
  calls: number;
  failed: number;
  promptTokens: number;
  outputTokens: number;
  tokens: number;
  cost: number;
  share: number;
}

export interface OverviewBreakdownProps {
  calls: LlmCall[];
  selectedModel: string;
  selectedProvider: string;
  onSelectModel: (modelHash: string) => void;
  onSelectProvider: (providerUrl: string) => void;
  onOpenCall: (callId: string) => void;
  onClearFilters: () => void;
}

const UNKNOWN_KEY = "__unknown__";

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

function callFreshInputTokens(call: LlmCall): number {
  const input = call.input_tokens ?? 0;
  if (call.request_type === "anthropic" || call.request_type === "messages") {
    return Math.max(0, input);
  }
  return Math.max(0, input - (call.cache_read_tokens ?? 0) - (call.cache_write_tokens ?? 0));
}

function calculateCallCost(call: LlmCall, pricing: TokenPricingSettings): number {
  const effectivePricing = call.unit_price ?? pricing;
  const freshInput = callFreshInputTokens(call);
  const cacheRead = Math.max(0, call.cache_read_tokens ?? 0);
  const cacheWrite = Math.max(0, call.cache_write_tokens ?? 0);
  const output = Math.max(0, call.output_tokens ?? 0);
  return (
    (freshInput / 1_000_000) * effectivePricing.input_per_million +
    (output / 1_000_000) * effectivePricing.output_per_million +
    (cacheRead / 1_000_000) * effectivePricing.cache_read_per_million +
    (cacheWrite / 1_000_000) * effectivePricing.cache_write_per_million
  );
}

function buildBreakdownRows(
  calls: LlmCall[],
  pricing: TokenPricingSettings,
  descriptor: (call: LlmCall) => {
    key: string;
    label: string;
    subtitle: string | null;
    modelHash: string | null;
    modelId: string | null;
    providerUrl: string | null;
    requestType: string | null;
    route: string | null;
  },
): BreakdownRow[] {
  const grouped = new Map<string, Omit<BreakdownRow, "share">>();

  for (const call of calls) {
    const info = descriptor(call);
    const freshInput = callFreshInputTokens(call);
    const cacheRead = Math.max(0, call.cache_read_tokens ?? 0);
    const cacheWrite = Math.max(0, call.cache_write_tokens ?? 0);
    const output = Math.max(0, call.output_tokens ?? 0);
    const promptTokens = freshInput + cacheRead + cacheWrite;
    const totalTokens = call.total_tokens ?? promptTokens + output;
    const failed = call.status === "completed" ? 0 : 1;
    const cost = calculateCallCost(call, pricing);

    const existing = grouped.get(info.key);
    if (existing) {
      existing.calls += 1;
      existing.failed += failed;
      existing.promptTokens += promptTokens;
      existing.outputTokens += output;
      existing.tokens += totalTokens;
      existing.cost += cost;
    } else {
      grouped.set(info.key, {
        key: info.key,
        label: info.label,
        subtitle: info.subtitle,
        modelHash: info.modelHash,
        modelId: info.modelId,
        providerUrl: info.providerUrl,
        requestType: info.requestType,
        route: info.route,
        latestCallId: call.call_id,
        calls: 1,
        failed,
        promptTokens,
        outputTokens: output,
        tokens: totalTokens,
        cost,
      });
    }
  }

  const list = [...grouped.values()].sort(
    (left, right) => right.tokens - left.tokens || right.calls - left.calls,
  );
  const totalTokens = list.reduce((sum, item) => sum + item.tokens, 0);
  const totalCalls = list.reduce((sum, item) => sum + item.calls, 0);

  return list.slice(0, 12).map((item) => ({
    ...item,
    share: totalTokens > 0 ? item.tokens / totalTokens : totalCalls > 0 ? item.calls / totalCalls : 0,
  }));
}

function formatShare(share: number): string {
  return `${(Math.max(0, Math.min(1, share)) * 100).toFixed(1)}%`;
}

export function OverviewBreakdown({
  calls,
  selectedModel,
  selectedProvider,
  onSelectModel,
  onSelectProvider,
  onOpenCall,
  onClearFilters,
}: OverviewBreakdownProps) {
  const { pricing } = useAppStore();
  const [tab, setTab] = useState<BreakdownTab>("model");

  const modelRows = useMemo(() => {
    const scoped = selectedProvider
      ? calls.filter((call) => call.provider_url === selectedProvider)
      : calls;
    return buildBreakdownRows(scoped, pricing, (call) => {
      const label = call.display_name || call.model_id || t("未知");
      return {
        key: call.model_hash || label || UNKNOWN_KEY,
        label,
        subtitle: call.model_id && call.model_id !== label ? call.model_id : null,
        modelHash: call.model_hash,
        modelId: call.model_id,
        providerUrl: call.provider_url,
        requestType: call.request_type,
        route: call.route,
      };
    });
  }, [calls, pricing, selectedProvider]);

  const providerRows = useMemo(() => {
    const scoped = selectedModel
      ? calls.filter((call) => call.model_hash === selectedModel)
      : calls;
    return buildBreakdownRows(scoped, pricing, (call) => {
      const host = formatProviderHost(call.provider_url);
      return {
        key: call.provider_url || UNKNOWN_KEY,
        label: host,
        subtitle: call.provider_url && call.provider_url !== host ? call.provider_url : call.provider_type || null,
        modelHash: null,
        modelId: null,
        providerUrl: call.provider_url,
        requestType: call.request_type,
        route: call.route,
      };
    });
  }, [calls, pricing, selectedModel]);

  const sessionRows = useMemo(() => {
    const scoped = calls.filter((call) => {
      if (selectedModel && call.model_hash !== selectedModel) return false;
      if (selectedProvider && call.provider_url !== selectedProvider) return false;
      return true;
    });
    return buildBreakdownRows(scoped, pricing, (call) => ({
      key: call.conversation_id || UNKNOWN_KEY,
      label: call.conversation_id || t("未知"),
      subtitle: call.display_name || call.model_id || null,
      modelHash: null,
      modelId: call.model_id,
      providerUrl: call.provider_url,
      requestType: call.request_type,
      route: call.route,
    }));
  }, [calls, pricing, selectedModel, selectedProvider]);

  const buildColumns = (
    dimensionLabel: string,
    activeSelectedKey: string | null,
    showLogo: boolean,
  ): DataTableColumn<BreakdownRow>[] => [
    {
      key: "name",
      title: dimensionLabel,
      render: (row) => {
        const isSelected = activeSelectedKey !== null && row.key === activeSelectedKey;
        return (
          <div className="flex min-w-0 items-center gap-2.5">
            {showLogo && (
              <ModelLogo
                modelId={row.modelId}
                displayName={row.modelId ? row.label : null}
                baseUrl={row.providerUrl}
                type={row.requestType}
                route={row.route}
                size="sm"
                framed
              />
            )}
            <div className="min-w-0 flex-1">
              <div className="truncate font-medium text-primary" title={row.label}>
                {row.label}
              </div>
              {row.subtitle && (
                <div className="truncate font-mono text-xs text-subtle" title={row.subtitle}>
                  {row.subtitle}
                </div>
              )}
            </div>
            {isSelected && (
              <Badge variant="accent" size="sm">
                {t("已筛选")}
              </Badge>
            )}
          </div>
        );
      },
    },
    {
      key: "calls",
      title: t("LLM 调用"),
      align: "right",
      width: "140px",
      render: (row) => (
        <div className="inline-flex items-center justify-end gap-1.5 tabular-nums">
          <span className="font-medium text-primary" title={formatInteger(row.calls)}>
            {formatInteger(row.calls)}
          </span>
          {row.failed > 0 && (
            <Badge variant="danger" size="sm">
              {row.failed} {t("异常")}
            </Badge>
          )}
        </div>
      ),
    },
    {
      key: "share",
      title: t("占比"),
      width: "180px",
      render: (row) => (
        <div className="flex items-center gap-2.5">
          <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
            <div
              className="h-full rounded-full bg-accent transition-all duration-200"
              style={{ width: `${Math.max(row.share > 0 ? 3 : 0, Math.min(100, row.share * 100))}%` }}
            />
          </div>
          <span className="w-11 shrink-0 text-right text-xs text-secondary tabular-nums">
            {formatShare(row.share)}
          </span>
        </div>
      ),
    },
    {
      key: "tokens",
      title: t("Token 消耗"),
      align: "right",
      width: "150px",
      render: (row) => (
        <div className="text-right tabular-nums">
          <div className="font-medium text-primary" title={formatInteger(row.tokens)}>
            {formatCompactInteger(row.tokens)}
          </div>
          <div className="text-[11px] text-subtle">
            {formatCompactInteger(row.promptTokens)} / {formatCompactInteger(row.outputTokens)}
          </div>
        </div>
      ),
    },
    {
      key: "cost",
      title: t("价值估算"),
      align: "right",
      width: "108px",
      render: (row) => (
        <span
          className="font-medium text-primary tabular-nums"
          title={`$${row.cost.toFixed(4)}`}
        >
          ${row.cost.toFixed(2)}
        </span>
      ),
    },
  ];

  const modelColumns = useMemo(
    () => buildColumns(t("模型"), selectedModel || null, true),
    [selectedModel],
  );
  const providerColumns = useMemo(
    () => buildColumns(t("供应商"), selectedProvider || null, true),
    [selectedProvider],
  );
  const sessionColumns = useMemo(() => buildColumns(t("会话"), null, true), []);

  const hasFilter = Boolean(selectedModel || selectedProvider);
  const emptyNode = (
    <EmptyState
      title={t("暂无数据")}
      description={t("当前筛选条件下暂无调用记录。")}
      className="border-0 bg-transparent py-10"
    />
  );

  return (
    <Tabs value={tab} onValueChange={(next) => setTab(next as BreakdownTab)}>
      <SectionCard
        title={t("调用分组统计")}
        description={
          tab === "session"
            ? t("点击会话行可打开最近一次调用详情。")
            : t("点击行可按模型或供应商联动筛选概览数据。")
        }
        icon={<Layers className="h-4 w-4" />}
        action={
          <div className="flex flex-wrap items-center gap-2">
            {hasFilter && (
              <Button variant="ghost" size="xs" onClick={onClearFilters}>
                <X className="h-3.5 w-3.5" />
                <span>{t("清除筛选")}</span>
              </Button>
            )}
            <TabsList>
              <TabsTrigger value="model">
                <Layers className="h-3.5 w-3.5" />
                <span>{t("按模型")}</span>
              </TabsTrigger>
              <TabsTrigger value="provider">
                <Server className="h-3.5 w-3.5" />
                <span>{t("按供应商")}</span>
              </TabsTrigger>
              <TabsTrigger value="session">
                <MessageSquare className="h-3.5 w-3.5" />
                <span>{t("按会话")}</span>
              </TabsTrigger>
            </TabsList>
          </div>
        }
        noPadding
      >
        <TabsContent value="model">
          <DataTable
            columns={modelColumns}
            rows={modelRows}
            rowKey={(row) => row.key}
            selectedRowKey={selectedModel || null}
            onRowClick={(row) => {
              if (!row.modelHash) return;
              onSelectModel(row.modelHash === selectedModel ? "" : row.modelHash);
            }}
            empty={emptyNode}
          />
        </TabsContent>

        <TabsContent value="provider">
          <DataTable
            columns={providerColumns}
            rows={providerRows}
            rowKey={(row) => row.key}
            selectedRowKey={selectedProvider || null}
            onRowClick={(row) => {
              if (row.key === UNKNOWN_KEY) return;
              onSelectProvider(row.key === selectedProvider ? "" : row.key);
            }}
            empty={emptyNode}
          />
        </TabsContent>

        <TabsContent value="session">
          <DataTable
            columns={sessionColumns}
            rows={sessionRows}
            rowKey={(row) => row.key}
            onRowClick={(row) => onOpenCall(row.latestCallId)}
            empty={emptyNode}
          />
        </TabsContent>
      </SectionCard>
    </Tabs>
  );
}
