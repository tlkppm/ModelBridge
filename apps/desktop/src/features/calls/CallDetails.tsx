import { useEffect, useMemo, useState, type ReactNode } from "react";
import {
  Activity,
  AlertCircle,
  Check,
  ChevronDown,
  ChevronRight,
  Clock,
  Code2,
  Coins,
  Copy,
  FileJson,
  Layers,
  Radio,
  Server,
  Waypoints,
} from "lucide-react";
import {
  Badge,
  BrandIcon,
  Button,
  Card,
  EmptyState,
  JsonEditor,
  SectionCard,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
  Tooltip,
} from "../../components/ui";
import type { CallDetail, LlmCall, TokenPricingSettings } from "../../shared/api";
import { cn } from "../../shared/lib/cn";
import { useAppStore } from "../../shared/store/appStore";
import { formatCompactInteger, formatInteger } from "../../shared/utils/numberFormat";
import {
  copyToClipboard,
  formatBytes,
  formatCallKindLabel,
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
  summarizeCallTokens,
} from "./callFormat";

type DetailTab = "overview" | "request" | "response" | "cursor-trace";
type TraceViewMode = "artifacts" | "raw";

interface LatencySegment {
  key: string;
  label: string;
  ms: number;
  percent: number;
  colorClass: string;
  dotClass: string;
}

function buildLatencyBreakdown(call: LlmCall): {
  totalMs: number | null;
  segments: LatencySegment[];
} {
  const milestones = [
    call.duration_ms,
    call.queue_ms,
    call.ttfb_ms,
    call.ttfr_ms,
    call.ttft_ms,
  ].filter((item): item is number => item != null && Number.isFinite(item) && item >= 0);

  if (milestones.length === 0) {
    return { totalMs: null, segments: [] };
  }

  const totalMs = Math.max(...milestones);
  if (totalMs <= 0) {
    return { totalMs: 0, segments: [] };
  }

  const clamp = (value: number | null) =>
    value != null && Number.isFinite(value) ? Math.min(totalMs, Math.max(0, value)) : null;

  const queueEnd = clamp(call.queue_ms) ?? 0;
  const ttfbCandidate = clamp(call.ttfb_ms);
  const ttfbEnd = ttfbCandidate != null ? Math.max(queueEnd, ttfbCandidate) : queueEnd;
  const firstResponseCandidate = clamp(call.ttft_ms) ?? clamp(call.ttfr_ms);
  const firstResponseEnd =
    firstResponseCandidate != null ? Math.max(ttfbEnd, firstResponseCandidate) : ttfbEnd;

  const rawSegments = [
    {
      key: "queue",
      label: t("排队等待"),
      ms: queueEnd,
      colorClass: "bg-warning",
      dotClass: "bg-warning",
    },
    {
      key: "ttfb",
      label: t("等待首字节"),
      ms: Math.max(0, ttfbEnd - queueEnd),
      colorClass: "bg-accent",
      dotClass: "bg-accent",
    },
    {
      key: "first-token",
      label: t("首字生成"),
      ms: Math.max(0, firstResponseEnd - ttfbEnd),
      colorClass: "bg-success",
      dotClass: "bg-success",
    },
    {
      key: "stream",
      label: t("流式输出"),
      ms: Math.max(0, totalMs - firstResponseEnd),
      colorClass: "bg-secondary/55",
      dotClass: "bg-secondary",
    },
  ].filter((segment) => segment.ms > 0);

  return {
    totalMs,
    segments: rawSegments.map((segment) => ({
      ...segment,
      percent: (segment.ms / totalMs) * 100,
    })),
  };
}

function tryDecodeBase64Utf8(input: string): string | null {
  try {
    const binary = atob(input);
    const bytes = Uint8Array.from(binary, (char) => char.charCodeAt(0));
    return new TextDecoder("utf-8", { fatal: false }).decode(bytes);
  } catch {
    return null;
  }
}

function hasMetadataContent(metadata: unknown): boolean {
  if (metadata == null) return false;
  if (typeof metadata === "object") {
    return Object.keys(metadata as Record<string, unknown>).length > 0;
  }
  return true;
}

export interface CallDetailsProps {
  detail: CallDetail;
  pricing?: TokenPricingSettings;
}

export function CallDetails({ detail, pricing: pricingProp }: CallDetailsProps) {
  const { pricing: storePricing } = useAppStore();
  const pricing = pricingProp ?? storePricing;
  const { call, request, response_chunks: chunks, cursor_trace: cursorTrace } = detail;

  const [activeTab, setActiveTab] = useState<DetailTab>("overview");
  const [traceViewMode, setTraceViewMode] = useState<TraceViewMode>("artifacts");
  const [expandedArtifacts, setExpandedArtifacts] = useState<Set<number>>(() => new Set([0]));

  useEffect(() => {
    if (activeTab === "cursor-trace" && !cursorTrace) {
      setActiveTab("overview");
    }
  }, [activeTab, cursorTrace]);

  useEffect(() => {
    setTraceViewMode("artifacts");
    setExpandedArtifacts(new Set([0]));
  }, [call.call_id]);

  const statusMeta = getCallStatusMeta(call.status);
  const tokens = useMemo(() => summarizeCallTokens(call, pricing), [call, pricing]);
  const latency = useMemo(() => buildLatencyBreakdown(call), [call]);

  const requestHeadersText = useMemo(
    () => (request ? JSON.stringify(request.headers, null, 2) : ""),
    [request],
  );
  const requestBodyText = useMemo(
    () => (request ? JSON.stringify(request.body, null, 2) : ""),
    [request],
  );
  const responseBody = useMemo(
    () => chunks.map((chunk) => chunk.data).join(""),
    [chunks],
  );
  const responseBytes = useMemo(
    () => chunks.reduce((total, chunk) => total + chunk.byte_count, 0),
    [chunks],
  );
  const rawTraceJson = useMemo(
    () =>
      cursorTrace
        ? JSON.stringify({ trace: cursorTrace.trace, artifacts: cursorTrace.artifacts }, null, 2)
        : "",
    [cursorTrace],
  );

  const toggleArtifact = (index: number) => {
    setExpandedArtifacts((current) => {
      const next = new Set(current);
      if (next.has(index)) next.delete(index);
      else next.add(index);
      return next;
    });
  };

  const hasError = Boolean(call.error_kind || call.error_message);
  const traceTotalMs =
    cursorTrace && cursorTrace.trace.finished_at_ms != null
      ? Math.max(0, cursorTrace.trace.finished_at_ms - cursorTrace.trace.received_at_ms)
      : null;
  const traceFirstResponseMs =
    cursorTrace && cursorTrace.trace.first_response_at_ms != null
      ? Math.max(0, cursorTrace.trace.first_response_at_ms - cursorTrace.trace.received_at_ms)
      : null;

  return (
    <Tabs
      value={activeTab}
      onValueChange={(next) => setActiveTab(next as DetailTab)}
      className="flex flex-col gap-4"
    >
      <TabsList variant="underline" className="w-full overflow-x-auto">
        <TabsTrigger value="overview" variant="underline">
          <Activity className="h-3.5 w-3.5" />
          <span>{t("概览")}</span>
        </TabsTrigger>
        <TabsTrigger value="request" variant="underline">
          <FileJson className="h-3.5 w-3.5" />
          <span>{t("请求内容")}</span>
          {request && (
            <Badge variant="neutral" size="sm">
              {formatBytes(request.byte_count)}
            </Badge>
          )}
        </TabsTrigger>
        <TabsTrigger value="response" variant="underline">
          <Radio className="h-3.5 w-3.5" />
          <span>{t("响应流")}</span>
          {chunks.length > 0 && (
            <Badge variant="neutral" size="sm">
              {chunks.length}
            </Badge>
          )}
        </TabsTrigger>
        {cursorTrace && (
          <TabsTrigger value="cursor-trace" variant="underline">
            <BrandIcon brand="cursor" size="xs" />
            <span>{t("Grok Build 追踪")}</span>
            <Badge variant="accent" size="sm">
              {cursorTrace.artifacts.length}
            </Badge>
          </TabsTrigger>
        )}
      </TabsList>

      <TabsContent value="overview" className="space-y-4">
        {hasError && (
          <div className="rounded-xl border border-danger/35 bg-danger-soft/55 p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2">
                <AlertCircle className="h-4 w-4 shrink-0 text-danger" />
                <span className="text-xs font-semibold text-danger">{t("调用错误信息")}</span>
                {call.error_kind && (
                  <Badge variant="danger" size="sm">
                    {call.error_kind}
                  </Badge>
                )}
                {call.http_status != null && (
                  <Badge variant={getHttpStatusVariant(call.http_status)} size="sm">
                    HTTP {call.http_status}
                  </Badge>
                )}
              </div>
              {call.error_message && (
                <CopyIconButton
                  text={call.error_message}
                  label={t("错误信息")}
                  showLabel
                />
              )}
            </div>
            {call.error_message && (
              <pre className="mt-2.5 max-h-44 overflow-auto whitespace-pre-wrap break-all rounded-lg border border-danger/20 bg-canvas/65 p-3 font-mono text-xs leading-relaxed text-primary">
                {call.error_message}
              </pre>
            )}
          </div>
        )}

        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-4">
          <MetricTile
            label={t("总 Token")}
            value={tokens.hasTokens ? formatCompactInteger(tokens.totalTokens) : "-"}
            tooltip={tokens.hasTokens ? formatInteger(tokens.totalTokens) : undefined}
            badge={
              tokens.hasTokens ? (
                <Tooltip
                  content={
                    <div className="space-y-0.5 font-mono text-xs tabular-nums">
                      <div>{formatUsd(tokens.totalCost, true)}</div>
                      <div className="text-secondary">
                        {formatUnitPriceBrief(tokens.unitPrice)} ({formatPricingSourceLabel(tokens.pricingSource)})
                      </div>
                    </div>
                  }
                >
                  <span className="inline-flex">
                    <Badge variant="accent" size="sm">
                      <Coins className="h-3 w-3" />
                      <span>{formatUsd(tokens.totalCost)}</span>
                    </Badge>
                  </span>
                </Tooltip>
              ) : undefined
            }
            subtext={
              tokens.hasTokens
                ? t("输入 {input} / 输出 {output}", {
                    input: formatCompactInteger(tokens.promptTokens),
                    output: formatCompactInteger(tokens.outputTokens),
                  })
                : t("本次调用无 Token 统计")
            }
          />
          <MetricTile
            label={t("输入 Token")}
            value={tokens.hasTokens ? formatCompactInteger(tokens.promptTokens) : "-"}
            tooltip={tokens.hasTokens ? formatInteger(tokens.promptTokens) : undefined}
            subtext={
              tokens.hasTokens
                ? t("非缓存 {fresh} | 估算 {cost}", {
                    fresh: formatCompactInteger(tokens.freshInput),
                    cost: formatUsd(tokens.inputCost),
                  })
                : t("消息 {messages} | 工具 {tools}", {
                    messages: call.message_count,
                    tools: call.tool_count,
                  })
            }
          />
          <MetricTile
            label={t("输出 Token")}
            value={tokens.hasTokens ? formatCompactInteger(tokens.outputTokens) : "-"}
            tooltip={tokens.hasTokens ? formatInteger(tokens.outputTokens) : undefined}
            subtext={
              tokens.reasoningTokens > 0
                ? t("含思考 {reasoning} | 估算 {cost}", {
                    reasoning: formatCompactInteger(tokens.reasoningTokens),
                    cost: formatUsd(tokens.outputCost),
                  })
                : tokens.hasTokens
                  ? t("估算费用 {cost}", { cost: formatUsd(tokens.outputCost) })
                  : "-"
            }
          />
          <MetricTile
            label={t("缓存命中")}
            value={tokens.cacheHitRate != null ? formatPercent(tokens.cacheHitRate) : "-"}
            badge={
              tokens.cacheRead > 0 ? (
                <Badge variant="success" size="sm">
                  {t("读 {count}", { count: formatCompactInteger(tokens.cacheRead) })}
                </Badge>
              ) : undefined
            }
            subtext={
              tokens.cacheRead > 0 || tokens.cacheWrite > 0
                ? t("写入 {write} | 读费 {cost}", {
                    write: formatCompactInteger(tokens.cacheWrite),
                    cost: formatUsd(tokens.cacheReadCost),
                  })
                : t("未触发提示词缓存")
            }
          />
        </div>

        <SectionCard
          title={t("延迟拆解")}
          description={t("排队、首字节、首个有效响应、首字文本与总耗时分布")}
          icon={<Clock className="h-4 w-4" />}
          action={
            <Badge variant="neutral" size="md">
              {t("总耗时 {duration}", { duration: formatDuration(call.duration_ms) })}
            </Badge>
          }
        >
          <div className="space-y-4">
            <div className="grid grid-cols-2 gap-3 sm:grid-cols-5">
              <LatencyChip label={t("排队耗时")} value={formatExactMs(call.queue_ms)} dotClass="bg-warning" />
              <LatencyChip label="TTFB" value={formatExactMs(call.ttfb_ms)} dotClass="bg-accent" />
              <LatencyChip label="TTFR" value={formatExactMs(call.ttfr_ms)} dotClass="bg-success" />
              <LatencyChip label="TTFT" value={formatExactMs(call.ttft_ms)} dotClass="bg-success" />
              <LatencyChip label={t("总耗时")} value={formatExactMs(call.duration_ms)} dotClass="bg-secondary" />
            </div>

            {latency.segments.length > 0 ? (
              <div className="space-y-2">
                <div className="flex h-3 w-full overflow-hidden rounded-full bg-muted p-0.5">
                  {latency.segments.map((segment) => (
                    <Tooltip
                      key={segment.key}
                      content={`${segment.label}: ${formatExactMs(segment.ms)} (${segment.percent.toFixed(1)}%)`}
                    >
                      <div
                        className={cn(
                          "h-full transition-all first:rounded-l-full last:rounded-r-full",
                          segment.colorClass,
                        )}
                        style={{ width: `${Math.max(segment.percent, 2)}%` }}
                      />
                    </Tooltip>
                  ))}
                </div>
                <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5 text-[11px] text-secondary tabular-nums">
                  {latency.segments.map((segment) => (
                    <div key={segment.key} className="inline-flex items-center gap-1.5">
                      <span className={cn("h-2 w-2 rounded-full", segment.dotClass)} />
                      <span>{segment.label}</span>
                      <span className="font-medium text-primary">{formatExactMs(segment.ms)}</span>
                      <span className="text-subtle">({segment.percent.toFixed(1)}%)</span>
                    </div>
                  ))}
                </div>
              </div>
            ) : (
              <div className="rounded-lg border border-border-subtle bg-muted/40 px-3 py-2.5 text-xs text-subtle">
                {t("暂无可拆解的阶段延迟数据")}
              </div>
            )}

            <div className="flex flex-wrap items-center gap-x-5 gap-y-1.5 border-t border-border-subtle pt-3 text-xs text-secondary tabular-nums">
              <span>{t("消息数")}：{formatInteger(call.message_count)}</span>
              <span>{t("工具数")}：{formatInteger(call.tool_count)}</span>
              <span>{t("请求字节")}：{formatBytes(call.request_bytes)}</span>
              <span>{t("响应字节")}：{formatBytes(call.response_bytes)}</span>
              <span>{t("流事件")}：{formatInteger(call.stream_event_count)}</span>
            </div>
          </div>
        </SectionCard>

        <SectionCard
          title={t("调用元信息")}
          icon={<Server className="h-4 w-4" />}
          action={
            <div className="flex items-center gap-1.5">
              <Badge variant={statusMeta.variant} size="sm">
                {statusMeta.label}
              </Badge>
              {call.http_status != null && (
                <Badge variant={getHttpStatusVariant(call.http_status)} size="sm">
                  HTTP {call.http_status}
                </Badge>
              )}
              <Badge variant={call.detailed ? "accent" : "neutral"} size="sm">
                {call.detailed ? t("详细记录") : t("精简记录")}
              </Badge>
            </div>
          }
        >
          <dl className="grid grid-cols-1 gap-x-5 gap-y-3.5 sm:grid-cols-2 lg:grid-cols-3">
            <MetaItem label="Call ID" value={call.call_id} mono copyable />
            <MetaItem label="Run ID" value={call.run_id} mono copyable />
            <MetaItem label="Conversation ID" value={call.conversation_id} mono copyable />
            <MetaItem label={t("显示名称")} value={call.display_name} />
            <MetaItem label="Model ID" value={call.model_id} mono copyable />
            <MetaItem label="Model Hash" value={call.model_hash ?? "-"} mono copyable={Boolean(call.model_hash)} />
            <MetaItem label={t("调用类型")} value={formatCallKindLabel(call.call_kind)} />
            <MetaItem label={t("路由")} value={formatRouteLabel(call.route)} />
            <MetaItem label={t("上游调用序号")} value={String(call.provider_call_index)} mono />
            <MetaItem label={t("上游类型")} value={formatProtocolLabel(call.provider_type)} />
            <MetaItem label={t("最终请求类型")} value={formatProtocolLabel(call.request_type)} />
            <MetaItem label={t("状态")} value={`${statusMeta.label} (${call.status})`} />
            <MetaItem label="Finish Reason" value={call.finish_reason ?? "-"} mono />
            <MetaItem label="HTTP Status" value={call.http_status != null ? String(call.http_status) : "-"} mono />
            <MetaItem label={t("思考强度")} value={call.reasoning_effort ?? "-"} />
            <MetaItem label="Fast" value={call.fast == null ? "-" : call.fast ? t("是") : t("否")} />
            <MetaItem label={t("详细记录")} value={call.detailed ? t("是") : t("否")} />
            <MetaItem label={t("创建时间")} value={`${formatFullTime(call.created_at_ms)} (${call.created_at_ms})`} mono />
            <MetaItem
              label={t("上游地址")}
              value={call.provider_url || "-"}
              mono
              copyable={Boolean(call.provider_url)}
              className="sm:col-span-2 lg:col-span-3"
            />
            <MetaItem
              label={t("最终请求地址")}
              value={call.request_url || "-"}
              mono
              copyable={Boolean(call.request_url)}
              className="sm:col-span-2 lg:col-span-3"
            />
          </dl>
        </SectionCard>
      </TabsContent>

      <TabsContent value="request" className="space-y-4">
        {request ? (
          <>
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-border-subtle bg-surface px-4 py-2.5 text-xs text-secondary">
              <div className="flex flex-wrap items-center gap-3 tabular-nums">
                <span>
                  {t("请求大小")}：<strong className="font-medium text-primary">{formatBytes(request.byte_count)}</strong>
                  <span className="ml-1 text-subtle">({formatInteger(request.byte_count)} B)</span>
                </span>
                <span>
                  {t("协议")}：<strong className="font-medium text-primary">{formatProtocolLabel(call.request_type)}</strong>
                </span>
              </div>
              {call.request_url && (
                <div className="flex min-w-0 max-w-full items-center gap-1.5">
                  <code className="truncate font-mono text-[11px] text-subtle">{call.request_url}</code>
                  <CopyIconButton text={call.request_url} label={t("请求地址")} />
                </div>
              )}
            </div>

            <CollapsiblePanel title={t("请求头")} defaultOpen>
              <JsonEditor
                ariaLabel={t("请求头")}
                value={requestHeadersText}
                readOnly
                height={200}
              />
            </CollapsiblePanel>

            <CollapsiblePanel title={t("请求体")} defaultOpen>
              <JsonEditor
                ariaLabel={t("请求体")}
                value={requestBodyText}
                readOnly
                height={440}
              />
            </CollapsiblePanel>
          </>
        ) : (
          <EmptyState
            icon={<FileJson className="h-5 w-5" />}
            title={t("未记录请求内容")}
            description={t("未记录请求内容，请开启详细记录后重试。")}
          />
        )}
      </TabsContent>

      <TabsContent value="response" className="space-y-4">
        {chunks.length > 0 ? (
          <>
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-border-subtle bg-surface px-4 py-2.5 text-xs text-secondary tabular-nums">
              <div className="flex flex-wrap items-center gap-4">
                <span>
                  {t("分块数")}：<strong className="font-medium text-primary">{formatInteger(chunks.length)}</strong>
                </span>
                <span>
                  {t("响应字节")}：<strong className="font-medium text-primary">{formatBytes(responseBytes)}</strong>
                  <span className="ml-1 text-subtle">({formatInteger(responseBytes)} B)</span>
                </span>
                <span>
                  {t("末块偏移")}：
                  <strong className="font-medium text-primary">
                    {formatExactMs(chunks[chunks.length - 1]?.received_offset_ms ?? null)}
                  </strong>
                </span>
              </div>
              <CopyIconButton text={responseBody} label={t("响应内容")} showLabel />
            </div>

            <CollapsiblePanel title={t("响应内容")} defaultOpen>
              <JsonEditor
                ariaLabel={t("响应流")}
                value={responseBody}
                readOnly
                autoFormat
                height={460}
              />
            </CollapsiblePanel>

            <CollapsiblePanel
              title={t("分块时间线")}
              badge={
                <Badge variant="neutral" size="sm">
                  {chunks.length}
                </Badge>
              }
            >
              <div className="max-h-72 divide-y divide-border-subtle overflow-y-auto rounded-lg border border-border-subtle bg-canvas/50">
                {chunks.map((chunk) => (
                  <div
                    key={chunk.seq}
                    className="flex items-center justify-between gap-3 px-3 py-2 text-xs hover:bg-hover/45"
                  >
                    <div className="flex min-w-0 items-center gap-2.5">
                      <Badge variant="neutral" size="sm" className="shrink-0 font-mono">
                        #{chunk.seq}
                      </Badge>
                      <span className="w-18 shrink-0 font-mono text-[11px] text-secondary tabular-nums">
                        +{formatInteger(chunk.received_offset_ms)} ms
                      </span>
                      <span className="w-16 shrink-0 text-[11px] text-subtle tabular-nums">
                        {formatBytes(chunk.byte_count)}
                      </span>
                      <code className="truncate font-mono text-[11px] text-primary">
                        {chunk.data.replace(/\s+/g, " ").trim() || "(empty)"}
                      </code>
                    </div>
                    <CopyIconButton text={chunk.data} label={t("分块内容")} />
                  </div>
                ))}
              </div>
            </CollapsiblePanel>
          </>
        ) : (
          <EmptyState
            icon={<Radio className="h-5 w-5" />}
            title={t("未记录响应内容")}
            description={t("未记录响应内容，请开启详细记录后重试。")}
          />
        )}
      </TabsContent>

      {cursorTrace && (
        <TabsContent value="cursor-trace" className="space-y-4">
          <SectionCard
            title={t("Trace 元数据摘要")}
            icon={<Waypoints className="h-4 w-4" />}
            action={
              <div className="flex items-center gap-1.5">
                <Badge variant={getCallStatusMeta(cursorTrace.trace.status).variant} size="sm">
                  {getCallStatusMeta(cursorTrace.trace.status).label}
                </Badge>
                {cursorTrace.trace.http_status != null && (
                  <Badge variant={getHttpStatusVariant(cursorTrace.trace.http_status)} size="sm">
                    HTTP {cursorTrace.trace.http_status}
                  </Badge>
                )}
                <Badge variant="outline" size="sm">
                  {formatRouteLabel(cursorTrace.trace.route)}
                </Badge>
              </div>
            }
          >
            <div className="space-y-3">
              <dl className="grid grid-cols-1 gap-x-5 gap-y-3 sm:grid-cols-2 lg:grid-cols-4">
                <MetaItem label="Request ID" value={cursorTrace.trace.request_id} mono copyable />
                <MetaItem
                  label="Conversation ID"
                  value={cursorTrace.trace.conversation_id ?? "-"}
                  mono
                  copyable={Boolean(cursorTrace.trace.conversation_id)}
                />
                <MetaItem label={t("模型")} value={cursorTrace.trace.model_id ?? "-"} mono />
                <MetaItem label={t("工件数")} value={formatInteger(cursorTrace.artifacts.length)} mono />
                <MetaItem
                  label={t("请求字节")}
                  value={`${formatBytes(cursorTrace.trace.request_bytes)} (${formatInteger(cursorTrace.trace.request_bytes)} B)`}
                  mono
                />
                <MetaItem
                  label={t("响应字节")}
                  value={`${formatBytes(cursorTrace.trace.response_bytes)} (${formatInteger(cursorTrace.trace.response_bytes)} B)`}
                  mono
                />
                <MetaItem
                  label={t("响应事件数")}
                  value={formatInteger(cursorTrace.trace.response_event_count)}
                  mono
                />
                <MetaItem
                  label={t("首响 / 总耗时")}
                  value={`${formatDuration(traceFirstResponseMs)} / ${formatDuration(traceTotalMs)}`}
                  mono
                />
              </dl>

              {cursorTrace.trace.error_message && (
                <div className="rounded-lg border border-danger/30 bg-danger-soft/50 p-3 text-xs text-danger">
                  <div className="font-semibold">{t("追踪错误信息")}</div>
                  <pre className="mt-1 whitespace-pre-wrap break-all font-mono text-[11px] text-primary">
                    {cursorTrace.trace.error_message}
                  </pre>
                </div>
              )}
            </div>
          </SectionCard>

          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="inline-flex items-center gap-1 rounded-lg border border-border-subtle bg-muted p-1">
              <Button
                variant={traceViewMode === "artifacts" ? "default" : "ghost"}
                size="xs"
                onClick={() => setTraceViewMode("artifacts")}
              >
                <Layers className="h-3.5 w-3.5" />
                <span>{t("按工件查看")}</span>
              </Button>
              <Button
                variant={traceViewMode === "raw" ? "default" : "ghost"}
                size="xs"
                onClick={() => setTraceViewMode("raw")}
              >
                <Code2 className="h-3.5 w-3.5" />
                <span>{t("完整原始 JSON")}</span>
              </Button>
            </div>
            {traceViewMode === "artifacts" && cursorTrace.artifacts.length > 0 && (
              <div className="flex items-center gap-1.5">
                <Button
                  variant="ghost"
                  size="xs"
                  onClick={() =>
                    setExpandedArtifacts(
                      new Set(cursorTrace.artifacts.map((_, index) => index)),
                    )
                  }
                >
                  {t("全部展开")}
                </Button>
                <Button
                  variant="ghost"
                  size="xs"
                  onClick={() => setExpandedArtifacts(new Set())}
                >
                  {t("全部收起")}
                </Button>
              </div>
            )}
          </div>

          {traceViewMode === "raw" ? (
            <CollapsiblePanel title={t("完整追踪数据")} defaultOpen>
              <JsonEditor
                ariaLabel={t("Grok Build 追踪")}
                value={rawTraceJson}
                readOnly
                height={520}
              />
            </CollapsiblePanel>
          ) : cursorTrace.artifacts.length === 0 ? (
            <EmptyState
              icon={<Layers className="h-5 w-5" />}
              title={t("暂无追踪工件")}
              description={t("该追踪记录尚未包含任何工件数据，可切换至完整原始 JSON 查看元信息。")}
            />
          ) : (
            <div className="space-y-3">
              {cursorTrace.artifacts.map((artifact, index) => (
                <TraceArtifactPanel
                  key={`${artifact.seq}-${artifact.artifact_type}`}
                  artifact={artifact}
                  open={expandedArtifacts.has(index)}
                  onToggle={() => toggleArtifact(index)}
                />
              ))}
            </div>
          )}
        </TabsContent>
      )}
    </Tabs>
  );
}

function MetricTile({
  label,
  value,
  tooltip,
  badge,
  subtext,
}: {
  label: string;
  value: string;
  tooltip?: string;
  badge?: ReactNode;
  subtext: string;
}) {
  return (
    <Card className="flex flex-col justify-between gap-2 p-3.5">
      <div className="flex items-center justify-between gap-2">
        <span className="text-[11px] font-medium text-secondary">{label}</span>
        {badge}
      </div>
      <div
        className="font-number text-xl font-semibold tracking-tight text-primary tabular-nums"
        title={tooltip}
      >
        {value}
      </div>
      <div className="truncate text-[11px] text-subtle tabular-nums" title={subtext}>
        {subtext}
      </div>
    </Card>
  );
}

function LatencyChip({
  label,
  value,
  dotClass,
}: {
  label: string;
  value: string;
  dotClass: string;
}) {
  return (
    <div className="rounded-lg border border-border-subtle bg-muted/45 px-3 py-2">
      <div className="flex items-center gap-1.5 text-[11px] text-secondary">
        <span className={cn("h-2 w-2 rounded-full", dotClass)} />
        <span>{label}</span>
      </div>
      <div className="mt-1 font-mono text-xs font-semibold text-primary tabular-nums">
        {value}
      </div>
    </div>
  );
}

function MetaItem({
  label,
  value,
  mono = false,
  copyable = false,
  className,
}: {
  label: string;
  value: string;
  mono?: boolean;
  copyable?: boolean;
  className?: string;
}) {
  return (
    <div className={cn("min-w-0 space-y-1", className)}>
      <dt className="text-[11px] font-medium text-subtle">{label}</dt>
      <dd className="flex items-center gap-1.5 min-w-0">
        <span
          className={cn(
            "min-w-0 flex-1 break-all text-xs text-primary",
            mono && "font-mono text-[11.5px]",
          )}
          title={value}
        >
          {value}
        </span>
        {copyable && value && value !== "-" && (
          <CopyIconButton text={value} label={label} />
        )}
      </dd>
    </div>
  );
}

function CopyIconButton({
  text,
  label,
  showLabel = false,
}: {
  text: string;
  label?: string;
  showLabel?: boolean;
}) {
  const [copied, setCopied] = useState(false);

  const handleCopy = () => {
    void copyToClipboard(text, label).then((ok) => {
      if (!ok) return;
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1400);
    });
  };

  if (showLabel) {
    return (
      <Button variant="ghost" size="xs" onClick={handleCopy}>
        {copied ? <Check className="h-3.5 w-3.5 text-success" /> : <Copy className="h-3.5 w-3.5" />}
        <span>{copied ? t("已复制") : t("复制")}</span>
      </Button>
    );
  }

  return (
    <Tooltip content={copied ? t("已复制") : t("复制")}>
      <button
        type="button"
        aria-label={t("复制")}
        onClick={handleCopy}
        className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-subtle transition-colors hover:bg-hover hover:text-primary"
      >
        {copied ? <Check className="h-3 w-3 text-success" /> : <Copy className="h-3 w-3" />}
      </button>
    </Tooltip>
  );
}

function CollapsiblePanel({
  title,
  badge,
  defaultOpen = false,
  children,
}: {
  title: string;
  badge?: ReactNode;
  defaultOpen?: boolean;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(defaultOpen);

  return (
    <section className="overflow-hidden rounded-xl border border-border-default bg-surface shadow-[var(--shadow-sm)]">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((current) => !current)}
        className="flex w-full items-center justify-between gap-3 px-4 py-3 text-left transition-colors hover:bg-hover/50"
      >
        <div className="flex items-center gap-2 min-w-0">
          {open ? (
            <ChevronDown className="h-4 w-4 shrink-0 text-subtle" />
          ) : (
            <ChevronRight className="h-4 w-4 shrink-0 text-subtle" />
          )}
          <span className="truncate text-xs font-semibold text-primary">{title}</span>
          {badge}
        </div>
        <span className="shrink-0 text-[11px] text-secondary">
          {open ? t("收起") : t("展开")}
        </span>
      </button>
      {open && (
        <div className="border-t border-border-subtle p-3.5">
          {children}
        </div>
      )}
    </section>
  );
}

function TraceArtifactPanel({
  artifact,
  open,
  onToggle,
}: {
  artifact: NonNullable<CallDetail["cursor_trace"]>["artifacts"][number];
  open: boolean;
  onToggle: () => void;
}) {
  const [decodeBase64, setDecodeBase64] = useState(false);

  const decodedText = useMemo(() => {
    if (!open || artifact.encoding !== "base64" || !decodeBase64) return null;
    return tryDecodeBase64Utf8(artifact.data);
  }, [artifact.data, artifact.encoding, decodeBase64, open]);

  const editorValue =
    artifact.encoding === "base64" && decodeBase64
      ? (decodedText ?? artifact.data)
      : artifact.data;

  const metadataText = useMemo(
    () => (hasMetadataContent(artifact.metadata) ? JSON.stringify(artifact.metadata, null, 2) : null),
    [artifact.metadata],
  );

  return (
    <section className="overflow-hidden rounded-xl border border-border-default bg-surface shadow-[var(--shadow-sm)]">
      <button
        type="button"
        aria-expanded={open}
        onClick={onToggle}
        className="flex w-full flex-wrap items-center justify-between gap-2 px-4 py-3 text-left transition-colors hover:bg-hover/50"
      >
        <div className="flex flex-wrap items-center gap-2 min-w-0">
          {open ? (
            <ChevronDown className="h-4 w-4 shrink-0 text-subtle" />
          ) : (
            <ChevronRight className="h-4 w-4 shrink-0 text-subtle" />
          )}
          <Badge variant="neutral" size="sm" className="font-mono">
            #{artifact.seq}
          </Badge>
          <span className="text-xs font-semibold text-primary">{artifact.artifact_type}</span>
          <Badge variant="outline" size="sm">
            {artifact.source}
          </Badge>
          <Badge variant={artifact.encoding === "base64" ? "warning" : "neutral"} size="sm">
            {artifact.encoding}
          </Badge>
        </div>
        <div className="flex items-center gap-3 text-[11px] text-secondary tabular-nums">
          <span>{formatBytes(artifact.byte_count)}</span>
          <span className="hidden sm:inline text-subtle">{formatFullTime(artifact.created_at_ms)}</span>
        </div>
      </button>

      {open && (
        <div className="space-y-3 border-t border-border-subtle p-3.5">
          {metadataText && (
            <div className="space-y-1.5">
              <div className="text-[11px] font-medium text-secondary">{t("工件元数据")}</div>
              <pre className="max-h-40 overflow-auto rounded-lg border border-border-subtle bg-canvas/65 p-2.5 font-mono text-[11px] text-primary">
                {metadataText}
              </pre>
            </div>
          )}

          <div className="space-y-1.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-[11px] font-medium text-secondary">{t("工件内容")}</span>
              {artifact.encoding === "base64" && (
                <Button
                  variant="ghost"
                  size="xs"
                  onClick={() => setDecodeBase64((current) => !current)}
                >
                  {decodeBase64 ? t("查看 Base64 原文") : t("尝试按 UTF-8 解码")}
                </Button>
              )}
            </div>
            <JsonEditor
              ariaLabel={t("追踪工件内容")}
              value={editorValue}
              readOnly
              autoFormat={artifact.encoding === "utf8" || decodeBase64}
              height={320}
            />
          </div>
        </div>
      )}
    </section>
  );
}
