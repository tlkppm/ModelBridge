import type { ReactNode } from "react";
import { RefreshCw } from "lucide-react";
import { Button, Tooltip } from "../components/ui";
import { cn } from "../shared/lib/cn";
import { appStore, useAppStore } from "../shared/store/appStore";

const maxWidthClass = {
  lg: "max-w-[980px]",
  xl: "max-w-[1240px]",
  "2xl": "max-w-[1480px]",
  full: "max-w-none",
};

export interface PageShellProps {
  title: ReactNode;
  description?: ReactNode;
  badge?: ReactNode;
  actions?: ReactNode;
  toolbar?: ReactNode;
  showRefresh?: boolean;
  onRefresh?: () => void;
  maxWidth?: keyof typeof maxWidthClass;
  noPadding?: boolean;
  children: ReactNode;
  className?: string;
}

export function PageShell({
  title,
  description,
  badge,
  actions,
  toolbar,
  showRefresh = false,
  onRefresh,
  maxWidth = "2xl",
  noPadding = false,
  children,
  className,
}: PageShellProps) {
  const { busy } = useAppStore();

  return (
    <div className="flex h-full w-full flex-col overflow-hidden bg-[var(--fabric-page)]">
      <header className="flex shrink-0 flex-col border-b border-[var(--fabric-hairline)] bg-[var(--fabric-page)]/90 backdrop-blur-sm">
        <div className="flex min-h-[60px] flex-wrap items-center justify-between gap-3 px-6 py-3">
          <div className="flex min-w-0 items-center gap-3">
            <div className="min-w-0">
              <div className="flex items-center gap-2.5">
                <h1 className="truncate text-[19px] font-semibold tracking-tight text-primary">
                  {title}
                </h1>
                {badge}
              </div>
              {description && (
                <p className="mt-0.5 truncate text-[13px] text-secondary">{description}</p>
              )}
            </div>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {actions}
            {showRefresh && (
              <Tooltip content={t("刷新")}>
                <Button
                  variant="default"
                  size="icon"
                  aria-label={t("刷新")}
                  disabled={busy}
                  onClick={onRefresh ?? (() => void appStore.refresh())}
                >
                  <RefreshCw className={cn("h-4 w-4", busy && "animate-spin")} />
                </Button>
              </Tooltip>
            )}
          </div>
        </div>
        {toolbar && (
          <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--fabric-hairline)] px-6 py-2.5">
            {toolbar}
          </div>
        )}
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div
          className={cn(
            "mx-auto w-full",
            maxWidthClass[maxWidth],
            !noPadding && "p-6",
            className,
          )}
        >
          {children}
        </div>
      </div>
    </div>
  );
}
