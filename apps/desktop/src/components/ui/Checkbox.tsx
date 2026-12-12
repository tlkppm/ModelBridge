import type { ReactNode } from "react";
import { cn } from "../../shared/lib/cn";
import { Checkbox as FabricCheckbox } from "../fabricui/checkbox";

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
    <FabricCheckbox
      id={id}
      size="sm"
      checked={checked}
      onCheckedChange={onCheckedChange}
      disabled={disabled}
      aria-label={ariaLabel}
      className={cn("shrink-0", disabled && "opacity-50")}
    />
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
