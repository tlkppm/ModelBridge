import { Activity, AlertCircle, Ban, CheckCircle2, Info, Loader2 } from "lucide-react";
import type { ModelConnectivityResult } from "../../shared/api";
import { Tooltip } from "../../components/ui";
import { cn } from "../../shared/lib/cn";

export type CursorModelTestState =
  | { status: "success"; result: ModelConnectivityResult }
  | { status: "error"; error: string }
  | { status: "cancelled" };

export function CursorModelTestResult({
  state,
  testing = false,
  compact = false,
  className,
}: {
  state?: CursorModelTestState;
  testing?: boolean;
  compact?: boolean;
  className?: string;
}) {
  if (testing) {
    if (compact) {
      return (
        <span
          className={cn(
            "inline-flex shrink-0 items-center gap-1.5 rounded-full border border-accent/25 bg-accent-soft px-2.5 py-0.5 text-[11px] font-medium text-accent",
            className,
          )}
        >
          <Loader2 className="h-3 w-3 animate-spin" />
          <span>{t("测试中")}</span>
        </span>
      );
    }
    return (
      <div
        className={cn(
          "flex items-center gap-2 rounded-lg border border-accent/25 bg-accent-soft/70 px-3 py-2 text-xs text-accent",
          className,
        )}
      >
        <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin" />
        <span className="truncate font-medium">{t("正在测试连通性")}</span>
      </div>
    );
  }

  if (!state) {
    if (compact) return null;
    return (
      <div
        className={cn(
          "flex items-center gap-2 rounded-lg border border-border-subtle bg-muted px-3 py-2 text-xs text-secondary",
          className,
        )}
      >
        <Activity className="h-3.5 w-3.5 shrink-0 text-subtle" />
        <span className="truncate">{t("未测试")}</span>
      </div>
    );
  }

  if (state.status === "cancelled") {
    if (compact) {
      return (
        <span
          className={cn(
            "inline-flex shrink-0 items-center gap-1 rounded-full border border-border-subtle bg-muted px-2.5 py-0.5 text-[11px] font-medium text-subtle",
            className,
          )}
        >
          <Ban className="h-3 w-3" />
          <span>{t("测试已取消")}</span>
        </span>
      );
    }
    return (
      <div
        className={cn(
          "flex items-center gap-2 rounded-lg border border-border-subtle bg-muted/70 px-3 py-2 text-xs text-subtle",
          className,
        )}
      >
        <Ban className="h-3.5 w-3.5 shrink-0" />
        <span className="truncate">{t("测试已取消")}</span>
      </div>
    );
  }

  if (state.status === "error") {
    const detail = (
      <div className="space-y-1">
        <div className="font-medium text-danger">{t("连通性测试失败")}</div>
        <div className="break-all font-mono text-[11px] text-secondary">{state.error}</div>
      </div>
    );

    if (compact) {
      return (
        <Tooltip content={detail} className="max-w-sm">
          <span
            className={cn(
              "inline-flex shrink-0 cursor-help items-center gap-1 rounded-full border border-danger/25 bg-danger-soft px-2.5 py-0.5 text-[11px] font-medium text-danger",
              className,
            )}
          >
            <AlertCircle className="h-3 w-3" />
            <span>{t("测试失败")}</span>
            <Info className="h-3 w-3 opacity-80" />
          </span>
        </Tooltip>
      );
    }

    return (
      <div
        className={cn(
          "flex items-start justify-between gap-2 rounded-lg border border-danger/25 bg-danger-soft/65 px-3 py-2 text-xs text-danger",
          className,
        )}
      >
        <div className="flex min-w-0 flex-1 items-start gap-2">
          <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span className="line-clamp-2 break-all leading-relaxed">{state.error}</span>
        </div>
        <Tooltip content={detail} className="max-w-sm">
          <button
            type="button"
            aria-label={t("查看错误详情")}
            className="mt-0.5 inline-flex shrink-0 items-center gap-1 rounded px-1 py-0.5 text-[11px] font-medium text-danger/90 transition-colors hover:bg-danger/15 hover:text-danger"
          >
            <Info className="h-3.5 w-3.5" />
          </button>
        </Tooltip>
      </div>
    );
  }

  const { result } = state;
  const speed = formatSpeed(result.tokens_per_second);
  const firstText = result.first_valid_response_ms === null ? "--" : `${result.first_valid_response_ms}`;
  const preview = result.output.trim();
  const detail = (
    <div className="space-y-1.5 text-[11px]">
      <div className="grid grid-cols-2 gap-x-4 gap-y-1 tabular-nums">
        <span className="text-subtle">{t("吞吐速度")}</span>
        <span className="text-right font-mono text-primary">{speed} tok/s</span>
        <span className="text-subtle">{t("首字延迟")}</span>
        <span className="text-right font-mono text-primary">
          {result.first_valid_response_ms === null ? "--" : `${result.first_valid_response_ms} ms`}
        </span>
        <span className="text-subtle">{t("总耗时")}</span>
        <span className="text-right font-mono text-primary">{result.duration_ms} ms</span>
        <span className="text-subtle">{t("输出 Token")}</span>
        <span className="text-right font-mono text-primary">
          {result.output_tokens}
          {result.tokens_estimated ? t("（估算）") : ""}
        </span>
      </div>
      <div className="border-t border-border-subtle pt-1.5">
        <div className="mb-0.5 text-subtle">{t("输出预览")}</div>
        <div className="max-h-28 overflow-y-auto whitespace-pre-wrap break-words font-mono text-secondary">
          {preview || "--"}
        </div>
      </div>
    </div>
  );

  if (compact) {
    return (
      <Tooltip content={detail} className="max-w-sm">
        <span
          className={cn(
            "inline-flex shrink-0 cursor-help items-center gap-1.5 rounded-full border border-success/25 bg-success-soft px-2.5 py-0.5 text-[11px] font-medium tabular-nums text-success",
            className,
          )}
        >
          <CheckCircle2 className="h-3 w-3" />
          <span>{speed} tok/s</span>
          <span className="h-2.5 w-px bg-success/30" />
          <span>{result.duration_ms} ms</span>
          <Info className="h-3 w-3 opacity-80" />
        </span>
      </Tooltip>
    );
  }

  return (
    <div
      className={cn(
        "flex flex-col gap-1.5 rounded-lg border border-success/25 bg-success-soft/55 px-3 py-2 text-xs",
        className,
      )}
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5 tabular-nums text-success">
          <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />
          <span className="font-semibold">{speed} tok/s</span>
          <span className="h-3 w-px bg-success/30" />
          <span className="text-[11px] text-secondary">
            TTFR {firstText} ms
          </span>
          <span className="h-3 w-px bg-border-default" />
          <span className="text-[11px] text-secondary">
            {result.duration_ms} ms
          </span>
        </div>
        <Tooltip content={detail} className="max-w-sm">
          <button
            type="button"
            aria-label={t("查看详情")}
            className="inline-flex shrink-0 items-center gap-1 rounded px-1.5 py-0.5 text-[11px] font-medium text-success/90 transition-colors hover:bg-success/15 hover:text-success"
          >
            <span>{t("详情")}</span>
            <Info className="h-3 w-3" />
          </button>
        </Tooltip>
      </div>
      {preview && (
        <div className="truncate font-mono text-[11px] text-secondary">
          {preview}
        </div>
      )}
    </div>
  );
}

function formatSpeed(value: number) {
  return Number.isFinite(value) ? value.toFixed(1) : "0.0";
}
