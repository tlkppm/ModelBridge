import { useCallback, useEffect, useState } from "react";
import { useNavigate, useParams } from "react-router-dom";
import {
  AlertTriangle,
  ArrowLeft,
  Check,
  Copy,
  FileWarning,
  Loader2,
  RefreshCw,
} from "lucide-react";
import { Badge, Button, EmptyState, ModelLogo, Tooltip, notify } from "../../components/ui";
import { api, type CallDetail } from "../../shared/api";
import { cn } from "../../shared/lib/cn";
import { useAppStore } from "../../shared/store/appStore";
import { CallDetails } from "./CallDetails";
import {
  copyToClipboard,
  formatFullTime,
  formatRouteLabel,
  getCallStatusMeta,
  getHttpStatusVariant,
  shortenId,
} from "./callFormat";

export function CallDetailsPage() {
  const { callId = "" } = useParams();
  const normalizedCallId = callId.trim();
  const navigate = useNavigate();
  const { pricing } = useAppStore();

  const [detail, setDetail] = useState<CallDetail | null>(null);
  const [loading, setLoading] = useState(Boolean(normalizedCallId));
  const [error, setError] = useState<string | null>(null);
  const [reloadKey, setReloadKey] = useState(0);
  const [copiedId, setCopiedId] = useState(false);

  useEffect(() => {
    setDetail(null);
    setError(null);
  }, [normalizedCallId]);

  useEffect(() => {
    if (!normalizedCallId) {
      setLoading(false);
      setError(null);
      return;
    }

    let cancelled = false;
    setLoading(true);
    setError(null);

    void api
      .call(normalizedCallId)
      .then((value) => {
        if (!cancelled) {
          setDetail(value);
          setLoading(false);
        }
      })
      .catch((cause) => {
        if (cancelled) return;
        const message = cause instanceof Error ? cause.message : String(cause);
        setLoading(false);
        setDetail((current) => {
          if (current) {
            notify.error(message);
          } else {
            setError(message);
          }
          return current;
        });
      });

    return () => {
      cancelled = true;
    };
  }, [normalizedCallId, reloadKey]);

  useEffect(() => {
    const previousTitle = document.title;
    if (detail?.call.display_name) {
      document.title = `${detail.call.display_name} - ${t("调用详情")}`;
    } else {
      document.title = t("调用详情");
    }
    return () => {
      document.title = previousTitle;
    };
  }, [detail?.call.display_name]);

  const handleBack = useCallback(() => {
    if (window.history.length > 1) {
      navigate(-1);
    } else {
      navigate("/calls");
    }
  }, [navigate]);

  const handleRefresh = useCallback(() => {
    if (!normalizedCallId || loading) return;
    setReloadKey((count) => count + 1);
  }, [loading, normalizedCallId]);

  const handleCopyCallId = useCallback(() => {
    if (!normalizedCallId) return;
    void copyToClipboard(normalizedCallId, "Call ID").then((ok) => {
      if (!ok) return;
      setCopiedId(true);
      window.setTimeout(() => setCopiedId(false), 1400);
    });
  }, [normalizedCallId]);

  const statusMeta = detail ? getCallStatusMeta(detail.call.status) : null;

  return (
    <div className="flex h-full w-full flex-col overflow-hidden bg-canvas text-primary">
      <header className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-b border-border-default bg-sidebar/85 px-5 py-3.5 backdrop-blur-sm">
        <div className="flex min-w-0 items-center gap-3">
          <Button variant="default" size="sm" onClick={handleBack}>
            <ArrowLeft className="h-3.5 w-3.5" />
            <span>{t("返回")}</span>
          </Button>

          {detail && (
            <ModelLogo
              modelId={detail.call.model_id}
              displayName={detail.call.display_name}
              baseUrl={detail.call.provider_url}
              type={detail.call.request_type}
              route={detail.call.route}
              size="sm"
              framed
            />
          )}

          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="truncate text-[16px] font-semibold tracking-tight text-primary">
                {detail?.call.display_name ?? t("调用详情")}
              </h1>
              {statusMeta && (
                <Badge variant={statusMeta.variant} size="sm">
                  {statusMeta.label}
                </Badge>
              )}
              {detail?.call.http_status != null && (
                <Badge variant={getHttpStatusVariant(detail.call.http_status)} size="sm">
                  HTTP {detail.call.http_status}
                </Badge>
              )}
              {detail && (
                <Badge
                  variant={detail.call.route === "cursor_official" ? "warning" : "accent"}
                  size="sm"
                >
                  {formatRouteLabel(detail.call.route)}
                </Badge>
              )}
            </div>

            <div className="mt-0.5 flex flex-wrap items-center gap-2 text-xs text-secondary">
              {detail && (
                <>
                  <span className="truncate font-mono text-[11px]">{detail.call.model_id}</span>
                  <span className="text-subtle">|</span>
                  <span className="tabular-nums text-[11px]">
                    {formatFullTime(detail.call.created_at_ms)}
                  </span>
                </>
              )}
              {normalizedCallId && (
                <>
                  {detail && <span className="text-subtle">|</span>}
                  <Tooltip content={normalizedCallId}>
                    <button
                      type="button"
                      onClick={handleCopyCallId}
                      className="inline-flex items-center gap-1 rounded px-1 py-0.5 font-mono text-[11px] text-subtle transition-colors hover:bg-hover hover:text-primary"
                    >
                      <span>{shortenId(normalizedCallId, 10, 6)}</span>
                      {copiedId ? (
                        <Check className="h-3 w-3 text-success" />
                      ) : (
                        <Copy className="h-3 w-3" />
                      )}
                    </button>
                  </Tooltip>
                </>
              )}
            </div>
          </div>
        </div>

        <div className="flex shrink-0 items-center gap-2">
          <Tooltip content={t("刷新")}>
            <Button
              variant="default"
              size="sm"
              aria-label={t("刷新")}
              disabled={loading || !normalizedCallId}
              onClick={handleRefresh}
            >
              <RefreshCw className={cn("h-3.5 w-3.5", loading && "animate-spin")} />
              <span>{t("刷新")}</span>
            </Button>
          </Tooltip>
        </div>
      </header>

      <main className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto w-full max-w-[1280px] p-6">
          {!normalizedCallId ? (
            <EmptyState
              icon={<FileWarning className="h-5 w-5 text-warning" />}
              title={t("缺少调用 ID")}
              description={t("当前地址未包含有效的调用 ID，请从调用列表中重新选择记录查看。")}
              action={
                <Button variant="primary" size="sm" onClick={() => navigate("/calls")}>
                  {t("返回调用列表")}
                </Button>
              }
            />
          ) : loading && !detail ? (
            <div className="flex flex-col items-center justify-center gap-3 rounded-xl border border-border-subtle bg-surface/60 py-20 text-xs text-secondary">
              <Loader2 className="h-5 w-5 animate-spin text-accent" />
              <span>{t("正在加载调用详情...")}</span>
            </div>
          ) : error && !detail ? (
            <EmptyState
              icon={<AlertTriangle className="h-5 w-5 text-danger" />}
              title={t("无法加载调用详情")}
              description={error}
              action={
                <>
                  <Button variant="primary" size="sm" onClick={handleRefresh}>
                    <RefreshCw className="h-3.5 w-3.5" />
                    <span>{t("重试")}</span>
                  </Button>
                  <Button variant="default" size="sm" onClick={() => navigate("/calls")}>
                    {t("返回调用列表")}
                  </Button>
                </>
              }
            />
          ) : detail ? (
            <CallDetails detail={detail} pricing={pricing} />
          ) : null}
        </div>
      </main>
    </div>
  );
}
