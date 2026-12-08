import type { ReactNode } from "react";
import * as CheckboxPrimitive from "@radix-ui/react-checkbox";
import { Check } from "lucide-react";
import { cn } from "../../shared/lib/cn";

export interface CheckboxProps {
  id?: string;
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  disabled?: boolean;
  label?: ReactNode;
  description?: ReactNode;
  ariaLabel?: string;
  className?: string;
}

export function Checkbox({
  id,
  checked,
  onCheckedChange,
  disabled,
  label,
  description,
  ariaLabel,
  className,
}: CheckboxProps) {
  const control = (
    <CheckboxPrimitive.Root
      id={id}
      checked={checked}
      onCheckedChange={(value) => onCheckedChange(value === true)}
      disabled={disabled}
      aria-label={ariaLabel}
      className={cn(
        "flex h-4 w-4 shrink-0 items-center justify-center rounded border transition-colors outline-none",
        "border-border-strong bg-muted focus-visible:ring-2 focus-visible:ring-accent/50",
        "data-[state=checked]:border-accent data-[state=checked]:bg-accent data-[state=checked]:text-white",
        "disabled:cursor-not-allowed disabled:opacity-45",
      )}
    >
      <CheckboxPrimitive.Indicator className="flex items-center justify-center">
        <Check className="h-3 w-3 stroke-[2.8]" />
      </CheckboxPrimitive.Indicator>
    </CheckboxPrimitive.Root>
  );

  if (!label && !description) {
    return <div className={cn("inline-flex items-center", className)}>{control}</div>;
  }

  return (
    <label
      htmlFor={id}
      className={cn(
        "flex items-start gap-2.5 select-none",
        disabled ? "cursor-not-allowed opacity-60" : "cursor-pointer",
        className,
      )}
    >
      <span className="mt-0.5">{control}</span>
      <span className="flex flex-col gap-0.5 min-w-0">
        {label && <span className="text-[13px] font-medium text-primary leading-snug">{label}</span>}
        {description && <span className="text-xs text-subtle leading-relaxed">{description}</span>}
      </span>
    </label>
  );
}
