import { useEffect, useState } from "react";
import { Gauge, RefreshCw } from "lucide-react";
import { Badge, Button, ModelLogo, SectionCard } from "../../components/ui";
import { api, type BridgePlanUsageResponse } from "../../shared/api";

function formatUsd(value: number): string {
  if (value >= 100) return `$${value.toFixed(0)}`;
  if (value >= 1) return `$${value.toFixed(2)}`;
  if (value > 0) return `$${value.toFixed(4)}`;
  return "$0.00";
}

function formatTokens(value: number): string {
  if (value >= 1_000_000_000) return `${(value / 1_000_000_000).toFixed(2)}B`;
  if (value >= 1_000_000) return `${(value / 1_000_000).toFixed(2)}M`;
  if (value >= 1_000) return `${(value / 1_000).toFixed(1)}K`;
  return String(Math.round(value));
}

function formatResetTime(value: string | null | undefined): string | null {
  if (!value) return null;
  const parsed = Date.parse(value);
  if (Number.isNaN(parsed)) return null;
  const diffMs = parsed - Date.now();
  if (diffMs <= 0) return null;
  const totalMinutes = Math.round(diffMs / 60_000);
  if (totalMinutes < 60) return `${totalMinutes}m`;
  const hours = Math.floor(totalMinutes / 60);
  const mins = totalMinutes % 60;
  if (hours < 24) return mins > 0 ? `${hours}h ${mins}m` : `${hours}h`;
  const days = Math.floor(hours / 24);
  const remHours = hours % 24;
  return remHours > 0 ? `${days}d ${remHours}h` : `${days}d`;
}

export function ProviderQuotaPoolCard({ refreshVersion }: { refreshVersion: number }) {
  const [data, setData] = useState<BridgePlanUsageResponse | null>(null);
  const [loading, setLoading] = useState(false);

  const load = async () => {
    try {
      setLoading(true);
      const next = await api.bridgePlanUsage();
      setData(next);
    } catch {
      return;
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    void load();
  }, [refreshVersion]);

  const bars = data?.quota_bars ?? [];
  const models = data?.model_usage ?? [];
  if (bars.length === 0 && models.length === 0) return null;

  return (
    <SectionCard
      icon={<Gauge className="h-4 w-4" />}
      title={t("配额池与官方定价消费")}
      description={t("同供应商账号自动合并展示，5h 与 7d 窗口独立核算，并按上游官方定价统计模型费用。")}
      action={
        <Button
          variant="ghost"
          size="sm"
          loading={loading}
          disabled={loading}
          onClick={() => void load()}
        >
          <RefreshCw className="h-3.5 w-3.5" />
          <span>{t("刷新")}</span>
        </Button>
      }
    >
      <div className="space-y-4">
        {bars.length > 0 ? (
          <div className="grid gap-3 md:grid-cols-2">
            {bars.map((bar) => {
              const used = Math.min(100, Math.max(0, Math.round(bar.used_percent)));
              const winLabel = bar.window_label || bar.windows[0]?.label || null;
              const resetText = formatResetTime(bar.resets_at ?? bar.windows[0]?.resets_at);
              return (
                <div
                  key={bar.id}
                  className="rounded-lg border border-border-subtle bg-muted/35 p-3.5"
                >
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex min-w-0 flex-wrap items-center gap-1.5">
                      <ModelLogo displayName={bar.provider} size="xs" />
                      <span className="truncate text-sm font-medium text-primary">
                        {bar.provider}
                      </span>
                      {winLabel ? (
                        <Badge variant="accent" size="sm">
                          {winLabel}
                        </Badge>
                      ) : null}
                      {bar.plan ? (
                        <Badge variant="neutral" size="sm">
                          {bar.plan}
                        </Badge>
                      ) : null}
                      {bar.account_count > 1 ? (
                        <Badge variant="outline" size="sm">
                          {t("{count} 账号", { count: bar.account_count })}
                        </Badge>
                      ) : null}
                    </div>
                    <span className="shrink-0 font-mono text-xs font-semibold text-primary tabular-nums">
                      {used}%
                    </span>
                  </div>
                  <div className="mt-2.5 h-1.5 w-full overflow-hidden rounded-full bg-border-subtle">
                    <div
                      className="h-full rounded-full bg-accent transition-all"
                      style={{ width: `${used}%` }}
                    />
                  </div>
                  <div className="mt-2 flex flex-wrap items-center justify-between gap-2 text-[11px] text-subtle">
                    <div className="flex flex-wrap items-center gap-2">
                      {resetText ? (
                        <span className="font-mono tabular-nums">
                          {t("重置 {time}", { time: resetText })}
                        </span>
                      ) : null}
                      {bar.spend_usd != null && bar.limit_usd != null ? (
                        <span className="font-mono tabular-nums">
                          {formatUsd(bar.spend_usd)} / {formatUsd(bar.limit_usd)}
                        </span>
                      ) : null}
                    </div>
                    {bar.gateway_sources.length > 0 ? (
                      <span>{bar.gateway_sources.join(" + ")}</span>
                    ) : null}
                  </div>
                </div>
              );
            })}
          </div>
        ) : null}

        {models.length > 0 ? (
          <div className="rounded-lg border border-border-subtle bg-muted/25 p-3.5">
            <div className="mb-2.5 flex items-center justify-between gap-2 text-xs">
              <span className="font-medium text-primary">
                {t("本月模型官方定价明细（{source}）", {
                  source: data?.pricing_source ?? "models.dev",
                })}
              </span>
              <span className="font-mono font-semibold text-primary tabular-nums">
                {formatUsd(data?.total_cost_usd ?? 0)}
              </span>
            </div>
            <div className="space-y-2.5">
              {models.slice(0, 8).map((item) => (
                <div key={item.model_id || item.model} className="space-y-1">
                  <div className="flex items-center justify-between gap-2 text-xs">
                    <div className="flex min-w-0 items-center gap-2">
                      <ModelLogo modelId={item.model_id} displayName={item.model} size="xs" />
                      <span className="truncate font-medium text-primary">{item.model}</span>
                      <span className="shrink-0 font-mono text-[11px] text-subtle tabular-nums">
                        {formatTokens(item.total_tokens)} · {item.calls}
                      </span>
                    </div>
                    <div className="flex shrink-0 items-center gap-3 font-mono text-[11px] tabular-nums">
                      <span className="text-subtle">
                        ${item.unit_price.input_per_million}/${item.unit_price.output_per_million}
                      </span>
                      <span className="text-secondary">{Math.round(item.share_percent)}%</span>
                      <span className="min-w-[54px] text-right font-semibold text-primary">
                        {formatUsd(item.cost_usd)}
                      </span>
                    </div>
                  </div>
                  <div className="h-1 w-full overflow-hidden rounded-full bg-border-subtle">
                    <div
                      className="h-full rounded-full bg-accent/80"
                      style={{ width: `${Math.min(100, Math.max(2, item.share_percent))}%` }}
                    />
                  </div>
                </div>
              ))}
            </div>
          </div>
        ) : null}
      </div>
    </SectionCard>
  );
}
