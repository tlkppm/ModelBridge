import { useCallback, useEffect, useRef, useState, type ComponentType } from "react";
import KeepAliveRouteOutlet from "keepalive-for-react-router";
import { NavLink, useLocation, useNavigate } from "react-router-dom";
import {
  Activity,
  Info,
  LayoutDashboard,
  Moon,
  RefreshCw,
  Settings,
  Sun,
} from "lucide-react";
import cursorIconUrl from "../shared/assets/icons/cursor.svg";
import { api } from "../shared/api";
import { Badge, Button, ConfirmDialog, Textarea, Tooltip, notify } from "../components/ui";
import { cn } from "../shared/lib/cn";
import { useI18n } from "../i18n/store";
import { appStore, useAppStore } from "../shared/store/appStore";
import { useUpdateStore } from "../shared/store/updateStore";
import { AdMenu } from "./ads/AdMenu";
import { FloatingAd } from "./ads/FloatingAd";
import { loadCachedAds, saveCachedAds } from "./ads/cache";
import { AdActionType, type AdAction, type AdSlot } from "./ads/types";

type NavEntry =
  | {
      kind: "page";
      path: string;
      label: string;
      icon: ComponentType<{ className?: string }> | string;
    }
  | { kind: "group"; label: string };

const keptAlivePages = ["/", "/calls", "/settings", "/harness/cursor", "/about"];
const readAdStorageKey = "cursor-byok:read-ad-ids";
const dismissedAdStorageKey = "cursor-byok:dismissed-ad-ids";

function loadStoredAdIds(key: string): Set<string> {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
    return new Set(
      Array.isArray(value) ? value.filter((id): id is string => typeof id === "string") : [],
    );
  } catch {
    return new Set();
  }
}

export function AppLayout() {
  const { busy, cursorHarness, ports, theme } = useAppStore();
  const { availableVersion } = useUpdateStore();
  const { locale } = useI18n();
  const location = useLocation();
  const navigate = useNavigate();

  const [ads, setAds] = useState<AdSlot[]>(() => loadCachedAds());
  const [activeAd, setActiveAd] = useState<AdSlot | null>(null);
  const [dismissCandidate, setDismissCandidate] = useState<AdSlot | null>(null);
  const [dismissReason, setDismissReason] = useState("");
  const [readAdIds, setReadAdIds] = useState(() => loadStoredAdIds(readAdStorageKey));
  const [dismissedAdIds, setDismissedAdIds] = useState(() => loadStoredAdIds(dismissedAdStorageKey));
  const dismissedAdIdsRef = useRef(dismissedAdIds);
  dismissedAdIdsRef.current = dismissedAdIds;
  const adTriggers = useRef(new Map<string, HTMLButtonElement>());
  const closeAd = useCallback(() => setActiveAd(null), []);

  const visibleAds = ads.filter(
    (ad) => ad.enabled && ad.placement === "menu" && !dismissedAdIds.has(ad.id),
  );

  const navItems: NavEntry[] = [
    { kind: "page", path: "/", label: t("数据概览"), icon: LayoutDashboard },
    { kind: "page", path: "/calls", label: t("调用详细"), icon: Activity },
    { kind: "group", label: t("模型配置") },
    { kind: "page", path: "/harness/cursor", label: "Grok Build", icon: cursorIconUrl },
    { kind: "group", label: t("设置") },
    { kind: "page", path: "/settings", label: t("系统设置"), icon: Settings },
    { kind: "page", path: "/about", label: t("关于"), icon: Info },
  ];

  useEffect(() => {
    let disposed = false;
    let pending = false;
    let lastRequestedAt = 0;
    setAds(loadCachedAds());
    setActiveAd(null);

    const refreshAds = () => {
      const now = Date.now();
      if (pending || now - lastRequestedAt < 10_000) return;
      pending = true;
      lastRequestedAt = now;
      void api
        .ads(dismissedAdIdsRef.current, locale)
        .then((runtime) => {
          saveCachedAds(runtime.slots);
          if (disposed) return;
          setAds(runtime.slots);
          setActiveAd((current) =>
            current ? (runtime.slots.find((ad) => ad.id === current.id) ?? null) : null,
          );
        })
        .catch(() => {})
        .finally(() => {
          pending = false;
        });
    };

    const refreshWhenVisible = () => {
      if (document.visibilityState === "visible") refreshAds();
    };

    refreshAds();
    window.addEventListener("focus", refreshAds);
    document.addEventListener("visibilitychange", refreshWhenVisible);
    return () => {
      disposed = true;
      window.removeEventListener("focus", refreshAds);
      document.removeEventListener("visibilitychange", refreshWhenVisible);
    };
  }, [locale]);

  const openAd = useCallback((ad: AdSlot) => {
    setReadAdIds((current) => {
      if (current.has(ad.id)) return current;
      const next = new Set(current).add(ad.id);
      try {
        localStorage.setItem(readAdStorageKey, JSON.stringify([...next]));
      } catch {}
      return next;
    });
    setActiveAd((current) => (current?.id === ad.id ? null : ad));
  }, []);

  const performAdAction = useCallback((action: AdAction) => {
    if (action.type !== AdActionType.OpenBrowser) return;
    void api.openExternalUrl(action.url).catch((cause) => {
      notify.error(cause instanceof Error ? cause.message : String(cause));
    });
  }, []);

  const openDismissAd = useCallback((ad: AdSlot) => {
    setDismissReason("");
    setDismissCandidate(ad);
  }, []);

  const closeDismissAd = useCallback(() => {
    setDismissCandidate(null);
    setDismissReason("");
  }, []);

  const dismissAd = useCallback(() => {
    if (!dismissCandidate) return;
    const dismissedId = dismissCandidate.id;
    const reason = dismissReason.trim();
    setDismissedAdIds((current) => {
      const next = new Set(current).add(dismissedId);
      try {
        localStorage.setItem(dismissedAdStorageKey, JSON.stringify([...next]));
      } catch {}
      return next;
    });
    setActiveAd((current) => (current?.id === dismissedId ? null : current));
    setDismissCandidate(null);
    setDismissReason("");
    void api.dismissAd(dismissedId, reason).catch(() => {});
  }, [dismissCandidate, dismissReason]);

  const isLight = theme === "default-light";

  return (
    <div className="flex h-full w-full overflow-hidden bg-canvas">
      <aside className="flex w-[224px] shrink-0 flex-col border-r border-border-subtle bg-sidebar">
        <nav
          className="flex flex-1 flex-col gap-0.5 overflow-y-auto px-2.5 py-3"
          aria-label={t("主菜单")}
        >
          {navItems.map((item) => {
            if (item.kind === "group") {
              return (
                <div
                  key={`group-${item.label}`}
                  className="mt-4 mb-1 px-2.5 text-[11px] font-semibold uppercase tracking-wider text-subtle first:mt-0"
                >
                  {item.label}
                </div>
              );
            }
            const IconComponent = typeof item.icon === "string" ? null : item.icon;
            return (
              <NavLink
                key={item.path}
                to={item.path}
                end={item.path === "/"}
                className={({ isActive }) =>
                  cn(
                    "group flex h-9 items-center gap-2.5 rounded-lg px-2.5 text-[13px] font-medium transition-colors",
                    isActive
                      ? "bg-active text-accent"
                      : "text-secondary hover:bg-hover hover:text-primary",
                  )
                }
              >
                {({ isActive }) => (
                  <>
                    {IconComponent ? (
                      <IconComponent
                        className={cn(
                          "h-4 w-4 shrink-0 transition-colors",
                          isActive ? "text-accent" : "text-subtle group-hover:text-primary",
                        )}
                      />
                    ) : (
                      <img
                        src={item.icon as string}
                        alt=""
                        className="h-4 w-4 shrink-0 rounded-[3px] object-contain"
                      />
                    )}
                    <span className="min-w-0 flex-1 truncate">{item.label}</span>
                    {item.path === "/harness/cursor" && cursorHarness && (
                      <Badge
                        variant={cursorHarness.settings_applied ? "success" : "neutral"}
                        size="sm"
                      >
                        {cursorHarness.settings_applied ? t("已接管") : t("未接管")}
                      </Badge>
                    )}
                    {item.path === "/settings" && availableVersion && (
                      <span
                        className="h-2 w-2 shrink-0 rounded-full bg-accent"
                        aria-hidden="true"
                      />
                    )}
                  </>
                )}
              </NavLink>
            );
          })}
        </nav>

        <AdMenu
          ads={visibleAds}
          activeAdId={activeAd?.id}
          dismissingAdId={dismissCandidate?.id}
          readAdIds={readAdIds}
          triggerRefs={adTriggers}
          onOpen={openAd}
          onDismiss={openDismissAd}
        />

        <div className="flex items-center justify-between gap-2 border-t border-border-subtle px-3 py-2.5">
          <button
            type="button"
            onClick={() => navigate("/settings")}
            className="flex min-w-0 items-center gap-1.5 rounded-md px-1.5 py-1 text-[11px] text-secondary transition-colors hover:bg-hover hover:text-primary"
            title={t("端口设置")}
          >
            <span
              className={cn(
                "h-2 w-2 shrink-0 rounded-full",
                ports.proxy_port > 0 ? "bg-success" : "bg-subtle",
              )}
            />
            <span className="truncate font-mono tabular-nums">
              {ports.proxy_port > 0 ? `:${ports.proxy_port}` : t("连接中…")}
            </span>
          </button>
          <div className="flex items-center gap-1">
            <Tooltip content={isLight ? t("默认暗色") : t("默认亮色")} side="top">
              <Button
                variant="ghost"
                size="icon-sm"
                aria-label={isLight ? t("默认暗色") : t("默认亮色")}
                onClick={() =>
                  appStore.selectTheme(isLight ? "default-dark" : "default-light")
                }
              >
                {isLight ? <Moon className="h-3.5 w-3.5" /> : <Sun className="h-3.5 w-3.5" />}
              </Button>
            </Tooltip>
            <Tooltip content={t("刷新")} side="top">
              <Button
                variant="ghost"
                size="icon-sm"
                aria-label={t("刷新")}
                disabled={busy}
                onClick={() => void appStore.refresh()}
              >
                <RefreshCw className={cn("h-3.5 w-3.5", busy && "animate-spin")} />
              </Button>
            </Tooltip>
          </div>
        </div>
      </aside>

      {activeAd && (
        <FloatingAd
          ad={activeAd}
          trigger={adTriggers.current.get(activeAd.id) ?? null}
          onClose={closeAd}
          onAction={performAdAction}
        />
      )}

      <ConfirmDialog
        open={dismissCandidate !== null}
        title={t("不再显示此广告")}
        description={t("你确认不想再看到此广告吗？")}
        cancelLabel={t("取消")}
        confirmLabel={t("确认")}
        onCancel={closeDismissAd}
        onConfirm={dismissAd}
      >
        <div className="flex flex-col gap-1.5">
          <label htmlFor="dismiss-ad-reason" className="text-xs font-medium text-secondary">
            {t("原因（可选）")}
          </label>
          <Textarea
            id="dismiss-ad-reason"
            value={dismissReason}
            maxLength={2000}
            rows={4}
            placeholder={t("可以告诉我们原因")}
            onChange={(event) => setDismissReason(event.target.value)}
          />
        </div>
      </ConfirmDialog>

      <main className="relative flex min-w-0 flex-1 flex-col overflow-hidden">
        <KeepAliveRouteOutlet
          activeCacheKey={location.pathname}
          include={keptAlivePages}
          max={keptAlivePages.length}
          enableActivity
          containerClassName="flex h-full w-full flex-col overflow-hidden"
          cacheNodeClassName="flex h-full w-full flex-col overflow-hidden"
        />
      </main>
    </div>
  );
}
