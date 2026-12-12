import { useMemo, useState } from "react";
import { Check, ChevronDown, Search } from "lucide-react";
import { cn } from "../../shared/lib/cn";
import { ModelLogo, type ModelBrandKey } from "./ModelLogo";
import { Popover, PopoverContent, PopoverTrigger } from "./Popover";

export interface ModelSelectOption {
  value: string;
  label: string;
  description?: string;
  group?: string;
  modelId?: string | null;
  baseUrl?: string | null;
  type?: string | null;
  route?: string | null;
  brand?: ModelBrandKey | null;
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
            "fui fui-select sel__trigger min-w-0 text-left disabled:cursor-not-allowed disabled:opacity-50",
            size === "sm" ? "h-8.5 text-[13px]" : "h-9.5 text-[13.5px]",
            className,
          )}
        >
          <span className="flex min-w-0 flex-1 items-center gap-2">
            {selected && (
              <ModelLogo
                brand={selected.brand}
                modelId={selected.modelId ?? selected.description ?? selected.value}
                displayName={selected.label}
                baseUrl={selected.baseUrl}
                type={selected.type}
                route={selected.route}
                size="xs"
              />
            )}
            <span className={cn("truncate", !selected && !value && !emptyOptionLabel && "text-subtle")}>
              {displayLabel}
            </span>
          </span>
          <ChevronDown className={cn("sel__chevron h-3.5 w-3.5 shrink-0 text-subtle", open && "rotate-180 text-primary")} />
        </button>
      </PopoverTrigger>
      <PopoverContent
        portalClassName="fui-select"
        className="w-[320px] max-w-[calc(100vw-32px)] p-0 overflow-hidden"
      >
        <div className="flex items-center gap-2 border-b border-[var(--fabric-hairline)] px-3 py-2.5">
          <Search className="h-3.5 w-3.5 shrink-0 text-subtle" />
          <input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={t("搜索模型…")}
            className="w-full bg-transparent text-[13px] text-primary placeholder:text-subtle outline-none"
          />
        </div>
        <div className="max-h-72 overflow-y-auto p-1.5">
          {emptyOptionLabel && !query.trim() && (
            <button
              type="button"
              aria-selected={value === ""}
              onClick={() => {
                onChange("");
                setOpen(false);
              }}
              className={cn(
                "sel__option w-full text-left text-[13px] outline-none",
                value === "" && "bg-[var(--fabric-raised)] font-medium text-primary",
              )}
            >
              <span className="truncate">{emptyOptionLabel}</span>
              {value === "" && <Check className="h-3.5 w-3.5 shrink-0 text-primary" />}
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
                      aria-selected={active}
                      onClick={() => {
                        onChange(item.value);
                        setOpen(false);
                      }}
                      className={cn(
                        "sel__option h-auto w-full py-2 text-left text-[13px] outline-none",
                        active && "bg-[var(--fabric-raised)] font-medium text-primary",
                      )}
                    >
                      <ModelLogo
                        brand={item.brand}
                        modelId={item.modelId ?? item.description ?? item.value}
                        displayName={item.label}
                        baseUrl={item.baseUrl}
                        type={item.type}
                        route={item.route}
                        size="sm"
                      />
                      <div className="min-w-0 flex-1">
                        <div className="truncate">{item.label}</div>
                        {item.description && (
                          <div className="truncate font-mono text-[11.5px] text-subtle">
                            {item.description}
                          </div>
                        )}
                      </div>
                      {active && <Check className="h-3.5 w-3.5 shrink-0 text-primary" />}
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
