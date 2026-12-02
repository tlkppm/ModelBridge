import { useState } from "react";
import type { LlmCall } from "../../shared/api";
import controls from "../../shared/ui/Controls.module.scss";
import { DataTable, type DataTableColumn } from "../../shared/ui/DataTable";
import { Icon } from "../../shared/ui/Icon";
import { TooltipTrigger } from "../../shared/ui/TooltipTrigger";
import { eyeIcon } from "../../shared/ui/icons";
import styles from "./CallTable.module.scss";

const value = (input: string | number | null) => input ?? "-";
const milliseconds = (input: number | null) => input == null ? "-" : `${input} ms`;

export function CallTable({ calls, onDetails }: { calls: LlmCall[]; onDetails: (call: LlmCall) => void }) {
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set());
  const toggleExpanded = (callId: string) => setExpanded((current) => {
    const next = new Set(current);
    if (next.has(callId)) next.delete(callId);
    else next.add(callId);
    return next;
  });
  const columns: DataTableColumn<LlmCall>[] = [
    {
      key: "status",
      header: t("状态"),
      render: (call) => (
        <span
          className={[styles.status, styles[call.status]]
            .filter(Boolean)
            .join(" ")}
        >
          {call.status}
        </span>
      ),
    },

    {
      key: "display_name",
      header: t("显示名称"),
      render: (call) => call.display_name,
      title: (call) => call.display_name,
    },
    {
      key: "created_at",
      header: t("时间"),
      render: (call) => new Date(call.created_at_ms).toLocaleString(),
    },
    {
      key: "model_id",
      header: t("模型名称"),
      render: (call) => call.model_id,
      title: (call) => call.model_id,
    },
    {
      key: "reasoning_effort",
      header: t("思考强度"),
      render: (call) => value(call.reasoning_effort),
    },
    {
      key: "fast",
      header: "Fast",
      render: (call) => call.fast == null ? "-" : call.fast ? t("是") : t("否"),
    },

    {
      key: "call_kind",
      header: t("调用类型"),
      render: (call) =>
        call.call_kind === "cursor_official" ? t("Cursor 官方") : "LLM",
    },
    {
      key: "route",
      header: t("路由"),
      render: (call) =>
        call.route === "cursor_official" ? t("Cursor 官方") : "BYOK",
    },

    // { key: "model_hash", header: "Model Hash", render: (call) => value(call.model_hash), title: (call) => call.model_hash ?? undefined },
    // { key: "provider_type", header: t("供应商类型"), render: (call) => call.provider_type },
    // { key: "provider_url", header: t("供应商地址"), render: (call) => call.provider_url, title: (call) => call.provider_url },
    // { key: "request_type", header: t("最终请求类型"), render: (call) => call.request_type },
    // { key: "request_url", header: t("最终请求地址"), render: (call) => call.request_url, title: (call) => call.request_url },
    {
      key: "finish_reason",
      header: "Finish Reason",
      render: (call) => value(call.finish_reason),
    },
    { key: "http", header: "HTTP", render: (call) => value(call.http_status) },
    {
      key: "duration",
      header: t("耗时"),
      render: (call) => milliseconds(call.duration_ms),
    },
    {
      key: "ttfb",
      header: "TTFB",
      render: (call) => milliseconds(call.ttfb_ms),
    },
    {
      key: "ttfr",
      header: "TTFR",
      render: (call) => milliseconds(call.ttfr_ms),
    },
    {
      key: "ttft",
      header: "TTFT",
      render: (call) => milliseconds(call.ttft_ms),
    },
    {
      key: "input_tokens",
      header: "Input Token",
      render: (call) => value(call.input_tokens),
    },
    {
      key: "output_tokens",
      header: "Output Token",
      render: (call) => value(call.output_tokens),
    },
    {
      key: "total_tokens",
      header: "Total Token",
      render: (call) => value(call.total_tokens),
    },
    {
      key: "cache_read",
      header: "Cache Read",
      render: (call) => value(call.cache_read_tokens),
    },
    {
      key: "cache_write",
      header: "Cache Write",
      render: (call) => value(call.cache_write_tokens),
    },
    {
      key: "reasoning_tokens",
      header: "Reasoning Token",
      render: (call) => value(call.reasoning_tokens),
    },
    {
      key: "message_count",
      header: t("消息数"),
      render: (call) => call.message_count,
    },
    {
      key: "tool_count",
      header: t("工具数"),
      render: (call) => call.tool_count,
    },
    {
      key: "detailed",
      header: t("详细记录"),
      render: (call) => (call.detailed ? t("是") : t("否")),
    },

    {
      key: "error_kind",
      header: "Error Kind",
      render: (call) => value(call.error_kind),
      title: (call) => call.error_kind ?? undefined,
    },
    {
      key: "error_message",
      header: "Error Message",
      render: (call) => value(call.error_message),
      title: (call) => call.error_message ?? undefined,
    },
    {
      key: "call_id",
      header: "Call ID",
      render: (call) => call.call_id,
      title: (call) => call.call_id,
    },
    {
      key: "run_id",
      header: "Run ID",
      render: (call) => call.run_id,
      title: (call) => call.run_id,
    },
    {
      key: "conversation_id",
      header: "Conversation ID",
      render: (call) => call.conversation_id,
      title: (call) => call.conversation_id,
    },
    {
      key: "call_index",
      header: "Call Index",
      render: (call) => call.provider_call_index,
    },
    {
      key: "actions",
      header: t("操作"),
      sticky: "right",
      render: (call) => (
        <TooltipTrigger label={t("查看详情")}>
          <button
            className={controls.iconButton}
            aria-label={t("查看详情")}
            onClick={() => onDetails(call)}
          >
            <Icon icon={eyeIcon} size="1.1em" />
          </button>
        </TooltipTrigger>
      ),
    },
  ];
  return <DataTable
    rows={calls}
    columns={columns}
    rowKey={(call) => call.call_id}
    minWidth={4180}
    expandedKeys={expanded}
    onToggleExpanded={(key) => toggleExpanded(String(key))}
    renderExpanded={(call) => <CallRowDetails call={call} onDetails={onDetails} />}
  />;
}

function CallRowDetails({ call, onDetails }: { call: LlmCall; onDetails: (call: LlmCall) => void }) {
  const values = [
    [t("供应商"), call.provider_url],
    [t("请求类型"), call.request_type],
    [t("请求地址"), call.request_url],
    [t("排队耗时"), milliseconds(call.queue_ms)],
    [t("首字节"), milliseconds(call.ttfb_ms)],
    [t("首个有效响应"), milliseconds(call.ttfr_ms)],
    [t("首个文本"), milliseconds(call.ttft_ms)],
    [t("请求字节"), value(call.request_bytes)],
    [t("响应字节"), value(call.response_bytes)],
    [t("流事件"), value(call.stream_event_count)],
    [t("会话"), call.conversation_id],
    [t("调用 ID"), call.call_id],
  ];
  return <div className={styles.expandedDetails}>
    <div className={styles.expandedGrid}>{values.map(([label, content]) => <div key={label}><span>{label}</span><code>{content}</code></div>)}</div>
    <button type="button" className={styles.detailsButton} onClick={() => onDetails(call)}>{t("打开完整详情")}</button>
  </div>;
}
