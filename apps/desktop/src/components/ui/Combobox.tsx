import {
  forwardRef,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
} from "react";
import { Check, ChevronDown } from "lucide-react";
import { cn } from "../../shared/lib/cn";
import { Input } from "./Input";
import { Popover, PopoverContent, PopoverTrigger } from "./Popover";

export interface ComboboxOption {
  value: string;
  label?: string;
  description?: string;
}

export interface ComboboxHandle {
  openAll: () => void;
  focus: () => void;
}

export interface ComboboxProps {
  id?: string;
  value: string;
  onChange: (value: string) => void;
  options: ComboboxOption[];
  placeholder?: string;
  disabled?: boolean;
  ariaLabel?: string;
  mono?: boolean;
  className?: string;
}

export const Combobox = forwardRef<ComboboxHandle, ComboboxProps>(function Combobox(
  { id, value, onChange, options, placeholder, disabled, ariaLabel, mono = false, className },
  ref,
) {
  const inputRef = useRef<HTMLInputElement>(null);
  const [open, setOpen] = useState(false);
  const [showAll, setShowAll] = useState(false);

  useImperativeHandle(ref, () => ({
    openAll: () => {
      setShowAll(true);
      setOpen(true);
      inputRef.current?.focus();
    },
    focus: () => {
      inputRef.current?.focus();
    },
  }));

  const filtered = useMemo(() => {
    const query = showAll ? "" : value.trim().toLowerCase();
    if (!query) return options;
    return options.filter((option) => {
      const target = `${option.value} ${option.label ?? ""} ${option.description ?? ""}`.toLowerCase();
      return target.includes(query);
    });
  }, [options, showAll, value]);

  const handleKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "ArrowDown") {
      setShowAll(true);
      setOpen(true);
    } else if (event.key === "Escape") {
      setOpen(false);
    }
  };

  return (
    <Popover open={open && options.length > 0 && !disabled} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <div className={cn("relative flex w-full items-center", className)}>
          <Input
            ref={inputRef}
            id={id}
            value={value}
            mono={mono}
            disabled={disabled}
            placeholder={placeholder}
            aria-label={ariaLabel}
            autoComplete="off"
            onFocus={() => {
              if (options.length > 0) {
                setShowAll(true);
                setOpen(true);
              }
            }}
            onChange={(event) => {
              onChange(event.target.value);
              setShowAll(false);
              if (options.length > 0) setOpen(true);
            }}
            onKeyDown={handleKeyDown}
            className={cn(options.length > 0 && "pr-8")}
          />
          {options.length > 0 && (
            <button
              type="button"
              tabIndex={-1}
              disabled={disabled}
              aria-label={t("展开选项")}
              onClick={() => {
                setShowAll(true);
                setOpen((prev) => !prev);
              }}
              className="absolute right-1.5 flex h-6 w-6 items-center justify-center rounded-md text-subtle hover:bg-hover hover:text-primary"
            >
              <ChevronDown className="h-3.5 w-3.5" />
            </button>
          )}
        </div>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        onOpenAutoFocus={(event) => event.preventDefault()}
        className="w-[var(--radix-popover-trigger-width)] max-h-64 overflow-y-auto p-1"
      >
        {filtered.length === 0 ? (
          <div className="px-3 py-2 text-xs text-subtle">{t("无匹配选项")}</div>
        ) : (
          filtered.map((option) => {
            const active = option.value === value;
            return (
              <button
                key={option.value}
                type="button"
                onClick={() => {
                  onChange(option.value);
                  setOpen(false);
                }}
                className={cn(
                  "flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs transition-colors",
                  active ? "bg-active text-accent font-medium" : "text-primary hover:bg-hover",
                )}
              >
                <div className="min-w-0 flex-1">
                  <div className="truncate font-mono">{option.label ?? option.value}</div>
                  {option.description && (
                    <div className="truncate text-[11px] text-subtle">{option.description}</div>
                  )}
                </div>
                {active && <Check className="h-3.5 w-3.5 shrink-0 text-accent" />}
              </button>
            );
          })
        )}
      </PopoverContent>
    </Popover>
  );
});
