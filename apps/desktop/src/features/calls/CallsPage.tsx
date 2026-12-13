import { useCallback, useEffect, useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import {
  AlertTriangle,
  ChevronLeft,
  ChevronRight,
  ExternalLink,
  Info,
  Loader2,
  RefreshCw,
  RotateCcw,
  Search,
  Settings,
  X,
} from "lucide-react";
import {
  Badge,
  Button,
  EmptyState,
  Input,
  Modal,
  ModelLogo,
  ModelSelect,
  Select,
  notify,
  type ModelSelectOption,
  type SelectOption,
} from "../../components/ui";
import { api, type CallDetail, type LlmCall } from "../../shared/api";
import { cn } from "../../shared/lib/cn";
import { appStore, useAppStore } from "../../shared/store/appStore";
import { modelProviderName } from "../../shared/utils/modelProvider";
import { PageShell } from "../../shell/PageShell";
import { CallDetails } from "./CallDetails";
import { CallTable } from "./CallTable";
import {
  formatFullTime,
  formatProviderHost,
  formatRouteLabel,
  getCallStatusMeta,
  normalizeCallStatus,
} from "./callFormat";

const CALL_REFRESH_INTERVAL_MS = 2_000;
const PAGE_SIZE = 25;

type StatusFilter = "" | "completed" | "failed" | "running" | "cancelled";
type RouteFilter = "" | "local_byok" | "cursor_official";

export function CallsPage() {
  const { calls, models, detailed, pricing } = useAppStore();
  const navigate = useNavigate();

  const [query, setQuery] = useState("");
  const [selectedModel, setSelectedModel] = useState("");
  const [statusFilter, setStatusFilter] = useState<StatusFilter>("");
  const [routeFilter, setRouteFilter] = useState<RouteFilter>("");
  const [page, setPage] = useState(1);
  const [enablingDetailed, setEnablingDetailed] = useState(false);

  const [activeCallId, setActiveCallId] = useState<string | null>(null);
  const [detail, setDetail] = useState<CallDetail | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [detailReloadKey, setDetailReloadKey] = useState(0);

  useEffect(() => {
    let disposed = false;
    const refreshCalls = () => {
      if (!disposed && document.visibilityState === "visible") {
        void appStore.refreshCalls();
      }
    };

    refreshCalls();
    const interval = window.setInterval(refreshCalls, CALL_REFRESH_INTERVAL_MS);
    window.addEventListener("focus", refreshCalls);
    document.addEventListener("visibilitychange", refreshCalls);
    return () => {
      disposed = true;
      window.clearInterval(interval);
      window.removeEventListener("focus", refreshCalls);
      document.removeEventListener("visibilitychange", refreshCalls);
    };
  }, []);

  useEffect(() => {
    if (!activeCallId) {
      setDetail(null);
      setDetailError(null);
      setDetailLoading(false);
      return;
    }

    let cancelled = false;
    setDetailLoading(true);
    setDetailError(null);
    void api
      .call(activeCallId)
      .then((value) => {
        if (!cancelled) {
          setDetail(value);
          setDetailLoading(false);
        }
      })
      .catch((cause) => {
        if (!cancelled) {
          setDetailError(cause instanceof Error ? cause.message : String(cause));
          setDetailLoading(false);
        }
      });

    return () => {
      cancelled = true;
    };
  }, [activeCallId, detailReloadKey]);

  const modelOptions = useMemo<ModelSelectOption[]>(() => {
    const byModelId = new Map<string, ModelSelectOption>();

    for (const model of models) {
      if (!byModelId.has(model.model_id)) {
        byModelId.set(model.model_id, {
          value: model.model_id,
          label: model.display_name,
          description: model.model_id,
          group: modelProviderName(model),
          modelId: model.model_id,
          baseUrl: model.base_url,
          type: model.type,
        });
      }
    }

    for (const call of calls) {
      if (!call.model_id || byModelId.has(call.model_id)) continue;
      byModelId.set(call.model_id, {
        value: call.model_id,
        label: call.display_name || call.model_id,
        description: call.model_id,
        group:
          call.route === "cursor_official"
            ? t("Grok Build 官方")
            : formatProviderHost(call.provider_url),
        modelId: call.model_id,
        baseUrl: call.provider_url,
        type: call.request_type,
        route: call.route,
      });
    }

    return [...byModelId.values()];
  }, [calls, models]);

  const statusOptions = useMemo<SelectOption[]>(
    () => [
      { value: "", label: t("全部状态") },
      { value: "completed", label: t("成功") },
      { value: "failed", label: t("失败") },
      { value: "running", label: t("运行中") },
      { value: "cancelled", label: t("已取消") },
    ],
    [],
  );

  const routeOptions = useMemo<SelectOption[]>(
    () => [
      { value: "", label: t("全部路由") },
      { value: "local_byok", label: t("本地 BYOK") },
      { value: "cursor_official", label: t("Grok Build 官方") },
    ],
    [],
  );

  const filteredCalls = useMemo(() => {
    const keyword = query.trim().toLowerCase();
    return calls.filter((call) => {
      if (selectedModel && call.model_id !== selectedModel) return false;
      if (statusFilter && normalizeCallStatus(call.status) !== statusFilter) return false;
      if (routeFilter && call.route !== routeFilter) return false;
      if (!keyword) return true;

      const statusLabel = getCallStatusMeta(call.status).label;
      const searchable = [
        call.display_name,
        call.model_id,
        call.call_id,
        call.run_id,
        call.conversation_id,
        call.status,
        statusLabel,
        call.http_status != null ? String(call.http_status) : "",
        call.error_kind ?? "",
        call.error_message ?? "",
        call.finish_reason ?? "",
        call.provider_url,
      ]
        .join(" ")
        .toLowerCase();
      return searchable.includes(keyword);
    });
  }, [calls, query, routeFilter, selectedModel, statusFilter]);

  const hasActiveFilters = Boolean(
    query.trim() || selectedModel || statusFilter || routeFilter,
  );

  useEffect(() => {
    setPage(1);
  }, [query, selectedModel, statusFilter, routeFilter]);

  const resetFilters = useCallback(() => {
    setQuery("");
    setSelectedModel("");
    setStatusFilter("");
    setRouteFilter("");
    setPage(1);
  }, []);

  const handleSelectCall = useCallback((call: LlmCall) => {
    setDetail((current) => (current?.call.call_id === call.call_id ? current : null));
    setActiveCallId(call.call_id);
  }, []);

  const handleOpenWindow = useCallback((call: LlmCall) => {
    void appStore.openCallDetails(call.call_id);
  }, []);

  const handleEnableDetailed = async () => {
    if (enablingDetailed) return;
    setEnablingDetailed(true);
    try {
      await appStore.updateDetailed(true);
      if (appStore.getSnapshot().detailed) {
        notify.success(t("已开启详细记录模式，后续调用将保存完整请求与响应体"));
      }
    } finally {
      setEnablingDetailed(false);
    }
  };

  const activeCall = useMemo(() => {
    if (!activeCallId) return null;
    if (detail?.call.call_id === activeCallId) return detail.call;
    return calls.find((call) => call.call_id === activeCallId) ?? null;
  }, [activeCallId, calls, detail]);

  const activeIndex = useMemo(() => {
    if (!activeCallId) return -1;
    return filteredCalls.findIndex((call) => call.call_id === activeCallId);
  }, [activeCallId, filteredCalls]);

  const canGoPrev = activeIndex > 0;
  const canGoNext = activeIndex >= 0 && activeIndex < filteredCalls.length - 1;

  const navigateDetailByOffset = (offset: number) => {
    const nextCall = filteredCalls[activeIndex + offset];
    if (!nextCall) return;
    setDetail(null);
    setActiveCallId(nextCall.call_id);
  };

  const activeStatusMeta = activeCall ? getCallStatusMeta(activeCall.status) : null;

  const countBadge = hasActiveFilters ? (
    <Badge variant="accent" size="md">
      {t("{filtered} / {total} 条", {
        filtered: filteredCalls.length,
        total: calls.length,
      })}
    </Badge>
  ) : (
    <Badge variant="neutral" size="md">
      {t("{count} 条", { count: calls.length })}
    </Badge>
  );

  const toolbar = (
    <div className="flex w-full flex-wrap items-center gap-2">
      <div className="relative min-w-[180px] flex-1 max-w-[320px]">
        <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-subtle" />
        <Input
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder={t("搜索模型、Call ID、状态或错误信息...")}
          aria-label={t("搜索调用记录")}
          className="h-8.5 pl-8 pr-7 text-[13px]"
        />
        {query && (
          <button
            type="button"
            aria-label={t("清空搜索")}
            onClick={() => setQuery("")}
            className="absolute right-1.5 top-1/2 flex h-5 w-5 -translate-y-1/2 items-center justify-center rounded text-subtle transition-colors hover:bg-hover hover:text-primary"
          >
            <X className="h-3 w-3" />
          </button>
        )}
      </div>

      <div className="w-[188px] shrink-0">
        <ModelSelect
          value={selectedModel}
          onChange={setSelectedModel}
          options={modelOptions}
          emptyOptionLabel={t("全部模型")}
          ariaLabel={t("按模型筛选")}
          size="sm"
        />
      </div>

      <div className="w-[116px] shrink-0">
        <Select
          value={statusFilter}
          onValueChange={(next) => setStatusFilter(next as StatusFilter)}
          options={statusOptions}
          ariaLabel={t("按状态筛选")}
          size="sm"
        />
      </div>

      <div className="w-[126px] shrink-0">
        <Select
          value={routeFilter}
          onValueChange={(next) => setRouteFilter(next as RouteFilter)}
          options={routeOptions}
          ariaLabel={t("按路由筛选")}
          size="sm"
        />
      </div>

      {hasActiveFilters && (
        <Button variant="ghost" size="xs" onClick={resetFilters}>
          <RotateCcw className="h-3.5 w-3.5" />
          <span>{t("重置筛选")}</span>
        </Button>
      )}
    </div>
  );

  return (
    <PageShell
      title={t("调用详细")}
      badge={countBadge}
      showRefresh
      onRefresh={() => void appStore.refresh()}
      toolbar={toolbar}
      maxWidth="full"
    >
      <div className="space-y-4">
        {!detailed && (
          <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border-default bg-surface px-4 py-3.5 shadow-[var(--shadow-sm)]">
            <div className="flex items-start gap-3 min-w-0">
              <span className="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-accent-soft text-accent">
                <Info className="h-4 w-4" />
              </span>
              <div className="min-w-0 text-[13px]">
                <div className="font-medium text-primary">
                  {t("当前处于精简记录模式")}
                </div>
                <p className="mt-0.5 text-xs text-secondary">
                  {t("仅记录耗时与 Token 指标。开启详细模式后，新调用将保存完整的请求头、请求体与响应流以供排查。")}
                </p>
              </div>
            </div>
            <div className="flex shrink-0 items-center gap-2">
              <Button
                variant="primary"
                size="sm"
                loading={enablingDetailed}
                onClick={() => void handleEnableDetailed()}
              >
                {t("开启详细模式")}
              </Button>
              <Button
                variant="default"
                size="sm"
                onClick={() => navigate("/settings")}
              >
                <Settings className="h-3.5 w-3.5" />
                <span>{t("前往设置")}</span>
              </Button>
            </div>
          </div>
        )}

        <CallTable
          calls={filteredCalls}
          pricing={pricing}
          selectedCallId={activeCallId}
          page={page}
          pageSize={PAGE_SIZE}
          onPageChange={setPage}
          onSelectCall={handleSelectCall}
          onOpenWindow={handleOpenWindow}
          hasActiveFilters={hasActiveFilters}
          onResetFilters={resetFilters}
        />
      </div>

      <Modal
        open={activeCallId !== null}
        onOpenChange={(open) => {
          if (!open) setActiveCallId(null);
        }}
        size="xl"
        className="max-w-[1060px]"
        title={
          <div className="flex flex-wrap items-center gap-2">
            {activeCall && (
              <ModelLogo
                modelId={activeCall.model_id}
                displayName={activeCall.display_name}
                baseUrl={activeCall.provider_url}
                type={activeCall.request_type}
                route={activeCall.route}
                size="sm"
                framed
              />
            )}
            <span className="truncate">{activeCall?.display_name ?? t("调用详情")}</span>
            {activeStatusMeta && (
              <Badge variant={activeStatusMeta.variant} size="sm">
                {activeStatusMeta.label}
              </Badge>
            )}
            {activeCall && (
              <Badge
                variant={activeCall.route === "cursor_official" ? "warning" : "accent"}
                size="sm"
              >
                {formatRouteLabel(activeCall.route)}
              </Badge>
            )}
          </div>
        }
        description={
          activeCall
            ? `${activeCall.model_id} | ${formatFullTime(activeCall.created_at_ms)} | ${activeCall.call_id}`
            : activeCallId ?? undefined
        }
        footer={
          <div className="flex w-full flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-1.5">
              {activeIndex >= 0 && (
                <>
                  <Button
                    variant="default"
                    size="xs"
                    disabled={!canGoPrev}
                    onClick={() => navigateDetailByOffset(-1)}
                  >
                    <ChevronLeft className="h-3.5 w-3.5" />
                    <span>{t("上一条")}</span>
                  </Button>
                  <Button
                    variant="default"
                    size="xs"
                    disabled={!canGoNext}
                    onClick={() => navigateDetailByOffset(1)}
                  >
                    <span>{t("下一条")}</span>
                    <ChevronRight className="h-3.5 w-3.5" />
                  </Button>
                  <span className="px-1.5 text-xs text-subtle tabular-nums">
                    {activeIndex + 1} / {filteredCalls.length}
                  </span>
                </>
              )}
            </div>

            <div className="flex items-center gap-2">
              <Button
                variant="ghost"
                size="xs"
                disabled={detailLoading || !activeCallId}
                onClick={() => setDetailReloadKey((count) => count + 1)}
              >
                <RefreshCw className={cn("h-3.5 w-3.5", detailLoading && "animate-spin")} />
                <span>{t("刷新")}</span>
              </Button>
              {activeCallId && (
                <Button
                  variant="default"
                  size="xs"
                  onClick={() => void appStore.openCallDetails(activeCallId)}
                >
                  <ExternalLink className="h-3.5 w-3.5" />
                  <span>{t("新窗口打开")}</span>
                </Button>
              )}
              <Button variant="secondary" size="xs" onClick={() => setActiveCallId(null)}>
                {t("关闭")}
              </Button>
            </div>
          </div>
        }
      >
        {detailLoading && !detail ? (
          <div className="flex flex-col items-center justify-center gap-3 py-16 text-xs text-secondary">
            <Loader2 className="h-5 w-5 animate-spin text-accent" />
            <span>{t("正在加载调用详情...")}</span>
          </div>
        ) : detailError && !detail ? (
          <EmptyState
            icon={<AlertTriangle className="h-5 w-5 text-danger" />}
            title={t("无法加载调用详情")}
            description={detailError}
            action={
              <Button
                variant="default"
                size="sm"
                onClick={() => setDetailReloadKey((count) => count + 1)}
              >
                <RefreshCw className="h-3.5 w-3.5" />
                <span>{t("重试")}</span>
              </Button>
            }
          />
        ) : detail ? (
          <CallDetails detail={detail} pricing={pricing} />
        ) : null}
      </Modal>
    </PageShell>
  );
}
