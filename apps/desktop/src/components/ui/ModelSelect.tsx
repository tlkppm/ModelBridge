import { useMemo, useState } from "react";
import { Check, ChevronDown, Search } from "lucide-react";
import { cn } from "../../shared/lib/cn";
import { Popover, PopoverContent, PopoverTrigger } from "./Popover";

export interface ModelSelectOption {
  value: string;
  label: string;
  description?: string;
  group?: string;
}

export interface ModelSelectProps {
  value: string;
  onChange: (value: string) => void;
  options: ModelSelectOption[];
  placeholder?: string;
  emptyOptionLabel?: string;
  disabled?: boolean;
  ariaLabel?: string;
  size?: "sm" | "md";
  className?: string;
}

export function ModelSelect({
  value,
  onChange,
  options,
  placeholder,
  emptyOptionLabel,
  disabled,
  ariaLabel,
  size = "md",
  className,
}: ModelSelectProps) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");

  const selected = useMemo(
    () => options.find((item) => item.value === value),
    [options, value],
  );

  const grouped = useMemo(() => {
    const q = query.trim().toLowerCase();
    const filtered = q
      ? options.filter((item) =>
          `${item.label} ${item.value} ${item.description ?? ""} ${item.group ?? ""}`
            .toLowerCase()
            .includes(q),
        )
      : options;

    const map = new Map<string, ModelSelectOption[]>();
    for (const item of filtered) {
      const groupName = item.group ?? "";
      const bucket = map.get(groupName);
      if (bucket) bucket.push(item);
      else map.set(groupName, [item]);
    }
    return [...map.entries()];
  }, [options, query]);

  const displayLabel = selected?.label ?? (value ? value : emptyOptionLabel ?? placeholder ?? t("选择模型"));

  return (
    <Popover
      open={open && !disabled}
      onOpenChange={(next) => {
        setOpen(next);
        if (!next) setQuery("");
      }}
    >
      <PopoverTrigger asChild>
        <button
          type="button"
          disabled={disabled}
          aria-label={ariaLabel}
          className={cn(
            "inline-flex w-full items-center justify-between gap-2 rounded-lg border border-border-default bg-muted px-3 text-left transition-colors outline-none",
            "hover:border-border-strong focus-visible:border-accent focus-visible:ring-2 focus-visible:ring-accent/25",
            "disabled:cursor-not-allowed disabled:opacity-50",
            size === "sm" ? "h-8 text-xs" : "h-9 text-[13px]",
            className,
          )}
        >
          <span className={cn("truncate", !selected && !value && !emptyOptionLabel && "text-subtle")}>
            {displayLabel}
          </span>
          <ChevronDown className="h-3.5 w-3.5 shrink-0 text-subtle" />
        </button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-[300px] max-w-[calc(100vw-32px)] p-0 overflow-hidden">
        <div className="flex items-center gap-2 border-b border-border-subtle px-3 py-2">
          <Search className="h-3.5 w-3.5 shrink-0 text-subtle" />
          <input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={t("搜索模型…")}
            className="w-full bg-transparent text-xs text-primary placeholder:text-subtle outline-none"
          />
        </div>
        <div className="max-h-72 overflow-y-auto p-1">
          {emptyOptionLabel && !query.trim() && (
            <button
              type="button"
              onClick={() => {
                onChange("");
                setOpen(false);
              }}
              className={cn(
                "flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs transition-colors",
                value === "" ? "bg-active text-accent font-medium" : "text-secondary hover:bg-hover hover:text-primary",
              )}
            >
              <span className="truncate">{emptyOptionLabel}</span>
              {value === "" && <Check className="h-3.5 w-3.5 shrink-0 text-accent" />}
            </button>
          )}
          {grouped.length === 0 ? (
            <div className="px-3 py-4 text-center text-xs text-subtle">{t("暂无匹配模型")}</div>
          ) : (
            grouped.map(([group, items]) => (
              <div key={group || "__ungrouped__"} className="mt-1 first:mt-0">
                {group && (
                  <div className="px-2.5 py-1 text-[11px] font-semibold uppercase tracking-wide text-subtle">
                    {group}
                  </div>
                )}
                {items.map((item) => {
                  const active = item.value === value;
                  return (
                    <button
                      key={item.value}
                      type="button"
                      onClick={() => {
                        onChange(item.value);
                        setOpen(false);
                      }}
                      className={cn(
                        "flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs transition-colors",
                        active ? "bg-active text-accent font-medium" : "text-primary hover:bg-hover",
                      )}
                    >
                      <div className="min-w-0 flex-1">
                        <div className="truncate">{item.label}</div>
                        {item.description && (
                          <div className="truncate font-mono text-[11px] text-subtle">
                            {item.description}
                          </div>
                        )}
                      </div>
                      {active && <Check className="h-3.5 w-3.5 shrink-0 text-accent" />}
                    </button>
                  );
                })}
              </div>
            ))
          )}
        </div>
      </PopoverContent>
    </Popover>
  );
}
