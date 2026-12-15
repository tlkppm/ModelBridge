import { useMemo } from "react";
import {
  Activity,
  Ban,
  CheckCircle2,
  ExternalLink,
  Eye,
  FileText,
  HelpCircle,
  Loader2,
  RotateCcw,
  XCircle,
  Zap,
} from "lucide-react";
import {
  Badge,
  Button,
  Card,
  DataTable,
  EmptyState,
  ModelLogo,
  Pagination,
  Tooltip,
  type DataTableColumn,
} from "../../components/ui";
import type { LlmCall, TokenPricingSettings } from "../../shared/api";
import { formatCompactInteger, formatInteger } from "../../shared/utils/numberFormat";
import {
  formatCompactTime,
  formatDuration,
  formatExactMs,
  formatFullTime,
  formatPercent,
  formatPricingSourceLabel,
  formatProtocolLabel,
  formatRouteLabel,
  formatUnitPriceBrief,
  formatUsd,
  getCallStatusMeta,
  getHttpStatusVariant,
  shortenId,
  summarizeCallTokens,
  type NormalizedCallStatus,
} from "./callFormat";

export interface CallTableProps {
  calls: LlmCall[];
  pricing: TokenPricingSettings;
  selectedCallId?: string | null;
  page: number;
  pageSize?: number;
  onPageChange: (page: number) => void;
  onSelectCall: (call: LlmCall) => void;
  onOpenWindow: (call: LlmCall) => void;
  hasActiveFilters?: boolean;
  onResetFilters?: () => void;
}

function StatusIcon({ kind }: { kind: NormalizedCallStatus }) {
  if (kind === "completed") return <CheckCircle2 className="h-3 w-3 shrink-0" />;
  if (kind === "failed") return <XCircle className="h-3 w-3 shrink-0" />;
  if (kind === "running") return <Loader2 className="h-3 w-3 shrink-0 animate-spin" />;
  if (kind === "cancelled") return <Ban className="h-3 w-3 shrink-0" />;
  return <HelpCircle className="h-3 w-3 shrink-0" />;
}

function firstLatencyLabel(call: LlmCall): { tag: string; value: number } | null {
  if (call.ttft_ms != null) return { tag: "TTFT", value: call.ttft_ms };
  if (call.ttfr_ms != null) return { tag: "TTFR", value: call.ttfr_ms };
  if (call.ttfb_ms != null) return { tag: "TTFB", value: call.ttfb_ms };
  return null;
}

export function CallTable({
  calls,
  pricing,
  selectedCallId = null,
  page,
  pageSize = 25,
  onPageChange,
  onSelectCall,
  onOpenWindow,
  hasActiveFilters = false,
  onResetFilters,
}: CallTableProps) {
  const pageCount = Math.max(1, Math.ceil(calls.length / pageSize));
  const safePage = Math.min(Math.max(1, page), pageCount);

  const pagedCalls = useMemo(() => {
    const start = (safePage - 1) * pageSize;
    return calls.slice(start, start + pageSize);
  }, [calls, pageSize, safePage]);

  const columns = useMemo<DataTableColumn<LlmCall>[]>(
    () => [
      {
        key: "created_at",
        title: t("时间"),
        width: "118px",
        className: "whitespace-nowrap",
        render: (call) => (
          <Tooltip
            content={
              <div className="space-y-1 font-mono text-xs">
                <div>{formatFullTime(call.created_at_ms)}</div>
                <div className="text-secondary">Call ID: {call.call_id}</div>
              </div>
            }
          >
            <div className="min-w-0 tabular-nums">
              <div className="text-[13px] font-medium text-primary">
                {formatCompactTime(call.created_at_ms)}
              </div>
              <div className="mt-0.5 truncate font-mono text-[11.5px] text-subtle">
                #{call.provider_call_index} {shortenId(call.call_id, 4, 4)}
              </div>
            </div>
          </Tooltip>
        ),
      },
      {
        key: "model",
        title: t("模型与路由"),
        render: (call) => (
          <div className="flex min-w-[196px] max-w-[340px] items-center gap-2.5">
            <ModelLogo
              modelId={call.model_id}
              displayName={call.display_name}
              baseUrl={call.provider_url}
              type={call.request_type}
              route={call.route}
              size="sm"
              framed
            />
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-1.5 min-w-0">
                <span
                  className="truncate text-[13.5px] font-medium text-primary"
                  title={call.display_name}
                >
                  {call.display_name}
                </span>
                {call.fast && (
                  <Badge variant="warning" size="sm" className="shrink-0">
                    <Zap className="h-2.5 w-2.5" />
                    <span>Fast</span>
                  </Badge>
                )}
                {call.reasoning_effort && (
                  <Badge variant="outline" size="sm" className="shrink-0">
                    {call.reasoning_effort}
                  </Badge>
                )}
              </div>
              <div className="mt-1 flex items-center gap-1.5 min-w-0">
                <Badge
                  variant={call.route === "cursor_official" ? "warning" : "accent"}
                  size="sm"
                  className="shrink-0"
                >
                  {formatRouteLabel(call.route)}
                </Badge>
                <span className="shrink-0 text-[11.5px] text-secondary">
                  {formatProtocolLabel(call.request_type)}
                </span>
                <span className="text-subtle">/</span>
                <span
                  className="truncate font-mono text-[11.5px] text-subtle"
                  title={call.model_id}
                >
                  {call.model_id}
                </span>
              </div>
            </div>
          </div>
        ),
      },
      {
        key: "status",
        title: t("状态"),
        width: "132px",
        className: "whitespace-nowrap",
        render: (call) => {
          const statusMeta = getCallStatusMeta(call.status);
          const hasError = Boolean(call.error_kind || call.error_message);
          const errorSummary = call.error_kind ?? call.error_message;
          const badgeGroup = (
            <div className="min-w-0">
              <div className="flex items-center gap-1.5">
                <Badge variant={statusMeta.variant} size="sm">
                  <StatusIcon kind={statusMeta.kind} />
                  <span>{statusMeta.label}</span>
                </Badge>
                {call.http_status != null && (
                  <Badge variant={getHttpStatusVariant(call.http_status)} size="sm">
                    {call.http_status}
                  </Badge>
                )}
              </div>
              {hasError && errorSummary ? (
                <div className="mt-1 max-w-[130px] truncate text-[11.5px] text-danger">
                  {errorSummary}
                </div>
              ) : call.finish_reason ? (
                <div className="mt-1 max-w-[130px] truncate font-mono text-[11.5px] text-subtle">
                  {call.finish_reason}
                </div>
              ) : null}
            </div>
          );

          if (!hasError) return badgeGroup;

          return (
            <Tooltip
              content={
                <div className="max-w-xs space-y-1 text-xs">
                  <div className="font-semibold text-danger">
                    {call.error_kind ?? t("调用失败")}
                    {call.http_status != null ? ` (HTTP ${call.http_status})` : ""}
                  </div>
                  {call.error_message && (
                    <div className="max-h-32 overflow-hidden whitespace-pre-wrap break-all font-mono text-primary">
                      {call.error_message.slice(0, 320)}
                      {call.error_message.length > 320 ? "..." : ""}
                    </div>
                  )}
                </div>
              }
            >
              {badgeGroup}
            </Tooltip>
          );
        },
      },
      {
        key: "latency",
        title: t("延迟"),
        align: "right",
        width: "112px",
        className: "whitespace-nowrap",
        render: (call) => {
          const firstLatency = firstLatencyLabel(call);
          return (
            <Tooltip
              content={
                <div className="space-y-0.5 font-mono text-xs tabular-nums">
                  <div>{t("排队")}: {formatExactMs(call.queue_ms)}</div>
                  <div>TTFB: {formatExactMs(call.ttfb_ms)}</div>
                  <div>TTFR: {formatExactMs(call.ttfr_ms)}</div>
                  <div>TTFT: {formatExactMs(call.ttft_ms)}</div>
                  <div>{t("总耗时")}: {formatExactMs(call.duration_ms)}</div>
                </div>
              }
            >
              <div className="text-right tabular-nums whitespace-nowrap">
                <div className="font-medium text-primary">
                  {formatDuration(call.duration_ms)}
                </div>
                <div className="mt-0.5 text-[11.5px] text-subtle">
                  {firstLatency
                    ? `${firstLatency.tag} ${formatDuration(firstLatency.value)}`
                    : "-"}
                </div>
              </div>
            </Tooltip>
          );
        },
      },
      {
        key: "usage",
        title: t("Token 与费用"),
        align: "right",
        width: "152px",
        className: "whitespace-nowrap",
        render: (call) => {
          const tokens = summarizeCallTokens(call, pricing);
          if (!tokens.hasTokens) {
            return (
              <div className="text-right tabular-nums whitespace-nowrap">
                <div className="text-subtle">-</div>
                <div className="mt-0.5 text-[11.5px] text-subtle">
                  {t("消息 {messages} | 工具 {tools}", {
                    messages: call.message_count,
                    tools: call.tool_count,
                  })}
                </div>
              </div>
            );
          }

          return (
            <Tooltip
              content={
                <div className="space-y-0.5 font-mono text-xs tabular-nums">
                  <div>{t("总计")}: {formatInteger(tokens.totalTokens)}</div>
                  <div>{t("输入")}: {formatInteger(tokens.promptTokens)}</div>
                  <div>{t("输出")}: {formatInteger(tokens.outputTokens)}</div>
                  {tokens.cacheRead > 0 && (
                    <div>{t("缓存读取")}: {formatInteger(tokens.cacheRead)}</div>
                  )}
                  {tokens.cacheWrite > 0 && (
                    <div>{t("缓存写入")}: {formatInteger(tokens.cacheWrite)}</div>
                  )}
                  {tokens.reasoningTokens > 0 && (
                    <div>{t("思考 Token")}: {formatInteger(tokens.reasoningTokens)}</div>
                  )}
                  <div>{t("估算费用")}: {formatUsd(tokens.totalCost, true)}</div>
                  <div className="text-secondary">
                    {t("计价")}: {formatUnitPriceBrief(tokens.unitPrice)} ({formatPricingSourceLabel(tokens.pricingSource)})
                  </div>
                </div>
              }
            >
              <div className="text-right tabular-nums whitespace-nowrap">
                <div className="flex items-center justify-end gap-1.5">
                  <span className="font-medium text-primary">
                    {formatCompactInteger(tokens.totalTokens)}
                  </span>
                  <span className="text-xs font-medium text-accent">
                    {formatUsd(tokens.totalCost)}
                  </span>
                </div>
                <div className="mt-0.5 flex items-center justify-end gap-1.5 text-[11.5px] text-subtle">
                  <span>
                    {formatCompactInteger(tokens.promptTokens)} / {formatCompactInteger(tokens.outputTokens)}
                  </span>
                  {tokens.cacheHitRate != null && (
                    <Badge variant="success" size="sm" className="px-1.5 py-0 text-[10.5px]">
                      {t("缓存 {rate}", { rate: formatPercent(tokens.cacheHitRate) })}
                    </Badge>
                  )}
                </div>
              </div>
            </Tooltip>
          );
        },
      },
      {
        key: "detailed",
        title: t("记录"),
        align: "center",
        width: "70px",
        className: "whitespace-nowrap",
        render: (call) => (
          <Tooltip
            content={
              call.detailed
                ? t("已记录完整请求体与响应流")
                : t("精简模式，仅记录指标与元数据")
            }
          >
            <span className="inline-flex">
              <Badge variant={call.detailed ? "accent" : "neutral"} size="sm">
                {call.detailed && <FileText className="h-3 w-3" />}
                <span>{call.detailed ? t("详细") : t("精简")}</span>
              </Badge>
            </span>
          </Tooltip>
        ),
      },
      {
        key: "actions",
        title: t("操作"),
        align: "right",
        width: "76px",
        className: "whitespace-nowrap",
        render: (call) => (
          <div
            className="flex items-center justify-end gap-1"
            onClick={(event) => event.stopPropagation()}
          >
            <Tooltip content={t("查看详情")}>
              <Button
                variant="ghost"
                size="icon-sm"
                aria-label={t("查看详情")}
                onClick={() => onSelectCall(call)}
              >
                <Eye className="h-3.5 w-3.5" />
              </Button>
            </Tooltip>
            <Tooltip content={t("新窗口打开")}>
              <Button
                variant="ghost"
                size="icon-sm"
                aria-label={t("新窗口打开")}
                onClick={() => onOpenWindow(call)}
              >
                <ExternalLink className="h-3.5 w-3.5" />
              </Button>
            </Tooltip>
          </div>
        ),
      },
    ],
    [onOpenWindow, onSelectCall, pricing],
  );

  const emptyNode = hasActiveFilters ? (
    <EmptyState
      icon={<Activity className="h-5 w-5" />}
      title={t("没有匹配的调用记录")}
      description={t("可以调整搜索关键字或放宽模型、状态与路由筛选条件。")}
      action={
        onResetFilters ? (
          <Button variant="default" size="sm" onClick={onResetFilters}>
            <RotateCcw className="h-3.5 w-3.5" />
            <span>{t("重置筛选")}</span>
          </Button>
        ) : undefined
      }
      className="border-0 bg-transparent py-12"
    />
  ) : (
    <EmptyState
      icon={<Activity className="h-5 w-5" />}
      title={t("暂无调用记录")}
      description={t("发起模型请求后，调用耗时、Token 用量与响应流将实时展示在此处。")}
      className="border-0 bg-transparent py-12"
    />
  );

  return (
    <Card className="overflow-hidden">
      <DataTable
        columns={columns}
        rows={pagedCalls}
        rowKey={(call) => call.call_id}
        selectedRowKey={selectedCallId}
        onRowClick={onSelectCall}
        empty={emptyNode}
        compact
      />
      {calls.length > 0 && (
        <Pagination
          page={safePage}
          pageSize={pageSize}
          total={calls.length}
          onPageChange={onPageChange}
        />
      )}
    </Card>
  );
}
