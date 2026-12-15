import type { BadgeProps } from "../../components/ui";
import { notify } from "../../components/ui";
import { api, type LlmCall, type TokenPricingSettings } from "../../shared/api";
import { formatInteger } from "../../shared/utils/numberFormat";

export type NormalizedCallStatus = "completed" | "failed" | "running" | "cancelled" | "other";

export interface CallStatusMeta {
  kind: NormalizedCallStatus;
  label: string;
  variant: NonNullable<BadgeProps["variant"]>;
}

export interface CallTokenSummary {
  hasTokens: boolean;
  freshInput: number;
  cacheRead: number;
  cacheWrite: number;
  promptTokens: number;
  outputTokens: number;
  reasoningTokens: number;
  totalTokens: number;
  cacheHitRate: number | null;
  inputCost: number;
  cacheReadCost: number;
  cacheWriteCost: number;
  outputCost: number;
  totalCost: number;
  unitPrice: TokenPricingSettings;
  pricingSource: string;
}

export function normalizeCallStatus(status: string): NormalizedCallStatus {
  const normalized = status.trim().toLowerCase();
  if (normalized === "completed" || normalized === "succeeded" || normalized === "ok") {
    return "completed";
  }
  if (normalized === "failed" || normalized === "error") {
    return "failed";
  }
  if (normalized === "running" || normalized === "pending" || normalized === "streaming") {
    return "running";
  }
  if (normalized === "cancelled" || normalized === "canceled" || normalized === "aborted") {
    return "cancelled";
  }
  return "other";
}

export function getCallStatusMeta(status: string): CallStatusMeta {
  const kind = normalizeCallStatus(status);
  if (kind === "completed") {
    return { kind, label: t("成功"), variant: "success" };
  }
  if (kind === "failed") {
    return { kind, label: t("失败"), variant: "danger" };
  }
  if (kind === "running") {
    return { kind, label: t("运行中"), variant: "accent" };
  }
  if (kind === "cancelled") {
    return { kind, label: t("已取消"), variant: "warning" };
  }
  return { kind, label: status || t("未知"), variant: "neutral" };
}

export function getHttpStatusVariant(status: number | null): NonNullable<BadgeProps["variant"]> {
  if (status == null) return "neutral";
  if (status >= 200 && status < 300) return "neutral";
  if (status >= 400 && status < 500) return "warning";
  if (status >= 500) return "danger";
  return "neutral";
}

export function formatRouteLabel(route: LlmCall["route"]): string {
  return route === "cursor_official" ? t("Grok Build 官方") : "BYOK";
}

export function formatCallKindLabel(callKind: LlmCall["call_kind"]): string {
  return callKind === "cursor_official" ? t("Grok Build 官方") : "LLM";
}

export function formatProtocolLabel(value: string): string {
  const normalized = value.trim().toLowerCase();
  if (normalized === "anthropic") return "Anthropic";
  if (normalized === "openai") return "OpenAI";
  if (normalized === "plugin") return "Plugin";
  if (normalized === "messages") return "Messages";
  if (normalized === "responses") return "Responses";
  if (normalized === "chat_completions" || normalized === "chat") return "Chat";
  return value || "-";
}

export function formatProviderHost(url: string): string {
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

export function formatDuration(ms: number | null): string {
  if (ms == null || !Number.isFinite(ms)) return "-";
  const safe = Math.max(0, ms);
  if (safe < 1_000) return `${Math.round(safe)} ms`;
  if (safe < 60_000) {
    const seconds = safe / 1_000;
    return `${seconds.toFixed(seconds < 10 ? 2 : 1)} s`;
  }
  const minutes = Math.floor(safe / 60_000);
  const remainingSeconds = (safe % 60_000) / 1_000;
  return `${minutes}m ${remainingSeconds.toFixed(1)}s`;
}

export function formatExactMs(ms: number | null): string {
  if (ms == null || !Number.isFinite(ms)) return "-";
  return `${formatInteger(Math.max(0, ms))} ms`;
}

export function formatBytes(bytes: number | null): string {
  if (bytes == null || !Number.isFinite(bytes)) return "-";
  const safe = Math.max(0, bytes);
  if (safe < 1_024) return `${Math.round(safe)} B`;
  if (safe < 1_024 * 1_024) return `${(safe / 1_024).toFixed(1)} KB`;
  return `${(safe / (1_024 * 1_024)).toFixed(2)} MB`;
}

function pad2(value: number): string {
  return String(value).padStart(2, "0");
}

export function formatCompactTime(ms: number): string {
  const date = new Date(ms);
  const now = new Date();
  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate();
  const timeText = `${pad2(date.getHours())}:${pad2(date.getMinutes())}:${pad2(date.getSeconds())}`;
  if (sameDay) return timeText;
  return `${pad2(date.getMonth() + 1)}-${pad2(date.getDate())} ${timeText}`;
}

export function formatFullTime(ms: number): string {
  return new Date(ms).toLocaleString();
}

export function shortenId(value: string, head = 8, tail = 4): string {
  if (value.length <= head + tail + 3) return value;
  return `${value.slice(0, head)}...${value.slice(-tail)}`;
}

function callFreshInputTokens(call: LlmCall): number {
  const input = Math.max(0, call.input_tokens ?? 0);
  if (call.request_type === "anthropic" || call.request_type === "messages") {
    return input;
  }
  return Math.max(0, input - (call.cache_read_tokens ?? 0) - (call.cache_write_tokens ?? 0));
}

export function summarizeCallTokens(call: LlmCall, pricing: TokenPricingSettings): CallTokenSummary {
  const effectivePricing = call.unit_price ?? pricing;
  const pricingSource = call.pricing_source ?? "fallback";
  const hasTokens =
    call.input_tokens != null ||
    call.output_tokens != null ||
    call.total_tokens != null ||
    call.cache_read_tokens != null ||
    call.cache_write_tokens != null;
  const freshInput = callFreshInputTokens(call);
  const cacheRead = Math.max(0, call.cache_read_tokens ?? 0);
  const cacheWrite = Math.max(0, call.cache_write_tokens ?? 0);
  const outputTokens = Math.max(0, call.output_tokens ?? 0);
  const reasoningTokens = Math.max(0, call.reasoning_tokens ?? 0);
  const promptTokens = freshInput + cacheRead + cacheWrite;
  const totalTokens = call.total_tokens != null ? Math.max(0, call.total_tokens) : promptTokens + outputTokens;
  const cacheHitRate = promptTokens > 0 && cacheRead > 0 ? cacheRead / promptTokens : null;

  const inputCost = (freshInput / 1_000_000) * effectivePricing.input_per_million;
  const cacheReadCost = (cacheRead / 1_000_000) * effectivePricing.cache_read_per_million;
  const cacheWriteCost = (cacheWrite / 1_000_000) * effectivePricing.cache_write_per_million;
  const outputCost = (outputTokens / 1_000_000) * effectivePricing.output_per_million;
  const totalCost = inputCost + cacheReadCost + cacheWriteCost + outputCost;

  return {
    hasTokens,
    freshInput,
    cacheRead,
    cacheWrite,
    promptTokens,
    outputTokens,
    reasoningTokens,
    totalTokens,
    cacheHitRate,
    inputCost,
    cacheReadCost,
    cacheWriteCost,
    outputCost,
    totalCost,
    unitPrice: effectivePricing,
    pricingSource,
  };
}

export function formatPricingSourceLabel(source: string): string {
  if (!source || source === "fallback") return t("兜底单价");
  if (source === "mixed") return t("官方 + 兜底");
  return source;
}

export function formatUnitPriceBrief(price: TokenPricingSettings): string {
  return `$${price.input_per_million}/$${price.output_per_million} /1M`;
}

export function formatUsd(amount: number, precise = false): string {
  if (!Number.isFinite(amount) || amount <= 0) return "$0.00";
  if (precise) return `$${amount.toFixed(5)}`;
  if (amount < 0.0001) return "<$0.0001";
  if (amount < 0.01) return `$${amount.toFixed(4)}`;
  return `$${amount.toFixed(3)}`;
}

export function formatPercent(rate: number | null): string {
  if (rate == null || !Number.isFinite(rate)) return "-";
  return `${(Math.max(0, Math.min(1, rate)) * 100).toFixed(1)}%`;
}

export async function copyToClipboard(text: string, label?: string): Promise<boolean> {
  if (!text) return false;
  try {
    await navigator.clipboard.writeText(text);
    notify.success(label ? t("已复制 {label}", { label }) : t("已复制到剪贴板"));
    return true;
  } catch {
    try {
      await api.copyCursorText(text);
      notify.success(label ? t("已复制 {label}", { label }) : t("已复制到剪贴板"));
      return true;
    } catch {
      notify.error(t("复制失败，请手动复制"));
      return false;
    }
  }
}
