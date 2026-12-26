import { type ComponentType } from "react";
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
import {
  Badge,
  BrandIcon,
  Button,
  Tooltip,
  type ModelBrandKey,
} from "../components/ui";
import { cn } from "../shared/lib/cn";
import { appStore, useAppStore } from "../shared/store/appStore";
import { useUpdateStore } from "../shared/store/updateStore";
import { GatewaySetup } from "../features/models/GatewaySetup";

type NavEntry =
  | {
      kind: "page";
      path: string;
      label: string;
      icon?: ComponentType<{ className?: string }>;
      brand?: ModelBrandKey;
    }
  | { kind: "group"; label: string };

const keptAlivePages = ["/", "/calls", "/settings", "/harness/cursor", "/about"];

export function AppLayout() {
  const { busy, cursorHarness, ports, theme } = useAppStore();
  const { availableVersion } = useUpdateStore();
  const location = useLocation();
  const navigate = useNavigate();

  const navItems: NavEntry[] = [
    { kind: "page", path: "/", label: t("数据概览"), icon: LayoutDashboard },
    { kind: "page", path: "/calls", label: t("调用详细"), icon: Activity },
    { kind: "group", label: t("模型配置") },
    { kind: "page", path: "/harness/cursor", label: "Grok Build", brand: "cursor" },
    { kind: "group", label: t("设置") },
    { kind: "page", path: "/settings", label: t("系统设置"), icon: Settings },
    { kind: "page", path: "/about", label: t("关于"), icon: Info },
  ];

  const isLight = theme === "default-light";

  return (
    <div className="flex h-full w-full overflow-hidden bg-[var(--fabric-page)]">
      <aside className="flex w-[228px] shrink-0 flex-col border-r border-[var(--fabric-hairline)] bg-[var(--fabric-surface)]">
        <nav
          className="flex flex-1 flex-col gap-1 overflow-y-auto px-3 py-3.5"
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
            const IconComponent = item.icon;
            return (
              <NavLink
                key={item.path}
                to={item.path}
                end={item.path === "/"}
                className={({ isActive }) =>
                  cn(
                    "group relative flex h-10 items-center gap-2.5 rounded-[11px] px-3 text-[13.5px] font-medium transition-colors",
                    isActive
                      ? "bg-[var(--fabric-selected)] text-[var(--fabric-on-selected)] shadow-[var(--fabric-slide-edge)]"
                      : "text-secondary hover:bg-[var(--fabric-raised)] hover:text-primary",
                  )
                }
              >
                {({ isActive }) => (
                  <>
                    {item.brand ? (
                      <BrandIcon
                        brand={item.brand}
                        size="sm"
                        className={cn(
                          "transition-colors",
                          isActive ? "text-current" : "text-secondary group-hover:text-primary",
                        )}
                      />
                    ) : IconComponent ? (
                      <IconComponent
                        className={cn(
                          "h-4 w-4 shrink-0 transition-colors",
                          isActive ? "text-current" : "text-subtle group-hover:text-primary",
                        )}
                      />
                    ) : null}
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
                        className="h-2 w-2 shrink-0 rounded-full bg-current opacity-80"
                        aria-hidden="true"
                      />
                    )}
                  </>
                )}
              </NavLink>
            );
          })}
        </nav>

        <div className="flex items-center justify-between gap-2 border-t border-[var(--fabric-hairline)] px-3 py-2.5">
          <button
            type="button"
            onClick={() => navigate("/settings")}
            className="flex min-w-0 items-center gap-2 rounded-[10px] px-2 py-1 text-xs text-secondary transition-colors hover:bg-[var(--fabric-raised)] hover:text-primary"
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
                {isLight ? <Moon className="h-4 w-4" /> : <Sun className="h-4 w-4" />}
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
                <RefreshCw className={cn("h-4 w-4", busy && "animate-spin")} />
              </Button>
            </Tooltip>
          </div>
        </div>
      </aside>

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
      <GatewaySetup />
    </div>
  );
}
