import type { HTMLAttributes, ReactNode } from "react";
import { cn } from "../../shared/lib/cn";

export function Card({
  className,
  ...props
}: HTMLAttributes<HTMLDivElement>) {
  return (
    <div
      className={cn(
        "rounded-xl border border-border-default bg-surface text-primary shadow-[var(--shadow-sm)]",
        className,
      )}
      {...props}
    />
  );
}

export interface SectionCardProps {
  id?: string;
  title: ReactNode;
  description?: ReactNode;
  icon?: ReactNode;
  action?: ReactNode;
  children: ReactNode;
  className?: string;
  contentClassName?: string;
  noPadding?: boolean;
}

export function SectionCard({
  id,
  title,
  description,
  icon,
  action,
  children,
  className,
  contentClassName,
  noPadding = false,
}: SectionCardProps) {
  return (
    <section
      id={id}
      className={cn(
        "rounded-xl border border-border-default bg-surface text-primary shadow-[var(--shadow-sm)] overflow-hidden",
        className,
      )}
    >
      <header className="flex flex-wrap items-center justify-between gap-3 border-b border-border-subtle px-5 py-3.5">
        <div className="flex items-center gap-2.5 min-w-0">
          {icon && (
            <div className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-muted text-secondary">
              {icon}
            </div>
          )}
          <div className="min-w-0">
            <h2 className="text-[13.5px] font-semibold leading-5 text-primary truncate">
              {title}
            </h2>
            {description && (
              <p className="mt-0.5 text-xs text-secondary">{description}</p>
            )}
          </div>
        </div>
        {action && <div className="flex items-center gap-2 shrink-0">{action}</div>}
      </header>
      <div className={cn(!noPadding && "p-5", contentClassName)}>{children}</div>
    </section>
  );
}
