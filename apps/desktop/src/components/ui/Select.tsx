import * as SelectPrimitive from "@radix-ui/react-select";
import { Check, ChevronDown } from "lucide-react";
import { cn } from "../../shared/lib/cn";

const EMPTY_SENTINEL = "__radix_select_empty__";

export interface SelectOption {
  value: string;
  label: string;
  description?: string;
  disabled?: boolean;
}

export interface SelectProps {
  value: string;
  onValueChange: (value: string) => void;
  options: SelectOption[];
  placeholder?: string;
  disabled?: boolean;
  ariaLabel?: string;
  size?: "sm" | "md";
  className?: string;
}

function encodeValue(value: string) {
  return value === "" ? EMPTY_SENTINEL : value;
}

function decodeValue(value: string) {
  return value === EMPTY_SENTINEL ? "" : value;
}

export function Select({
  value,
  onValueChange,
  options,
  placeholder,
  disabled,
  ariaLabel,
  size = "md",
  className,
}: SelectProps) {
  return (
    <SelectPrimitive.Root
      value={encodeValue(value)}
      onValueChange={(next) => onValueChange(decodeValue(next))}
      disabled={disabled}
    >
      <SelectPrimitive.Trigger
        aria-label={ariaLabel}
        className={cn(
          "inline-flex w-full items-center justify-between gap-2 rounded-lg border border-border-default bg-elevated px-3 text-primary transition-colors outline-none",
          "hover:border-border-strong focus:border-accent focus:ring-2 focus:ring-accent/25",
          "disabled:cursor-not-allowed disabled:opacity-50",
          size === "sm" ? "h-8.5 text-[13px]" : "h-9.5 text-[13.5px]",
          className,
        )}
      >
        <SelectPrimitive.Value placeholder={placeholder} className="truncate" />
        <SelectPrimitive.Icon asChild>
          <ChevronDown className="h-3.5 w-3.5 shrink-0 text-subtle" />
        </SelectPrimitive.Icon>
      </SelectPrimitive.Trigger>
      <SelectPrimitive.Portal>
        <SelectPrimitive.Content
          position="popper"
          sideOffset={4}
          className="z-[150] max-h-72 min-w-[var(--radix-select-trigger-width)] overflow-hidden rounded-xl border border-border-default bg-elevated p-1 text-primary shadow-[var(--shadow-md)] animate-ui-popover"
        >
          <SelectPrimitive.Viewport className="p-0.5">
            {options.map((option) => (
              <SelectPrimitive.Item
                key={option.value || EMPTY_SENTINEL}
                value={encodeValue(option.value)}
                disabled={option.disabled}
                className={cn(
                  "relative flex w-full cursor-pointer select-none items-center justify-between gap-2 rounded-lg py-2 pl-3 pr-8 text-[13px] outline-none transition-colors",
                  "data-[highlighted]:bg-hover data-[state=checked]:text-accent data-[state=checked]:font-medium",
                  "data-[disabled]:pointer-events-none data-[disabled]:opacity-45",
                )}
              >
                <div className="flex flex-col min-w-0">
                  <SelectPrimitive.ItemText>{option.label}</SelectPrimitive.ItemText>
                  {option.description && (
                    <span className="text-xs text-subtle truncate">{option.description}</span>
                  )}
                </div>
                <SelectPrimitive.ItemIndicator className="absolute right-2.5 flex items-center text-accent">
                  <Check className="h-3.5 w-3.5" />
                </SelectPrimitive.ItemIndicator>
              </SelectPrimitive.Item>
            ))}
          </SelectPrimitive.Viewport>
        </SelectPrimitive.Content>
      </SelectPrimitive.Portal>
    </SelectPrimitive.Root>
  );
}
