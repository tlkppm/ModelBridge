import { useState } from "react";
import { Check, ChevronDown } from "lucide-react";
import { cn } from "../../shared/lib/cn";
import { Popover, PopoverClose, PopoverContent, PopoverTrigger } from "./Popover";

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

export function Select({
  value,
  onValueChange,
  options,
  placeholder,
  disabled,
  ariaLabel,
  size,
  className,
}: SelectProps) {
  const [open, setOpen] = useState(false);
  const selected = options.find((option) => option.value === value);
  const focusTarget = selected && !selected.disabled ? selected : options.find((option) => !option.disabled);

  return (
    <Popover role="listbox" open={open && !disabled} onOpenChange={setOpen} sideOffset={5}>
      <PopoverTrigger asChild>
        <button
          type="button"
          disabled={disabled}
          aria-label={ariaLabel}
          className={cn(
            "fui fui-select sel__trigger min-w-0 text-[13.5px] disabled:cursor-not-allowed disabled:opacity-50",
            size === "sm" && "h-8.5 text-[13px]",
            className,
          )}
        >
          <span className="truncate">{selected?.label ?? placeholder}</span>
          <ChevronDown className={cn("sel__chevron h-3.5 w-3.5 shrink-0 text-subtle", open && "rotate-180 text-primary")} />
        </button>
      </PopoverTrigger>
      <PopoverContent
        aria-label={ariaLabel}
        portalClassName="fui-select"
        className="max-h-[min(18rem,var(--available-height))] min-w-[var(--trigger-width)] max-w-[calc(100vw-16px)] p-1.5"
      >
        {options.map((option) => (
          <PopoverClose
            key={option.value}
            role="option"
            aria-selected={option.value === value}
            disabled={option.disabled}
            tabIndex={option === focusTarget ? 0 : -1}
            onClick={() => {
              if (option.value !== value) onValueChange(option.value);
            }}
            className="sel__option w-full text-left text-[13px] outline-none disabled:opacity-45"
          >
            <span className="sel__option-label">{option.label}</span>
            {option.description && <span className="sel__option-meta truncate">{option.description}</span>}
            {option.value === value && <Check className="h-3.5 w-3.5 shrink-0 text-primary" />}
          </PopoverClose>
        ))}
      </PopoverContent>
    </Popover>
  );
}
