import { Switch as FabricSwitch } from "../fabricui/switch";
import { cn } from "../../shared/lib/cn";

export interface SwitchProps {
  id?: string;
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  disabled?: boolean;
  ariaLabel?: string;
  size?: "sm" | "md";
  className?: string;
}

export function Switch({ id, checked, onCheckedChange, disabled, ariaLabel, size, className }: SwitchProps) {
  return (
    <FabricSwitch
      id={id}
      checked={checked}
      onCheckedChange={onCheckedChange}
      disabled={disabled}
      aria-label={ariaLabel}
      className={cn("peer", size === "sm" && "switch--sm", className)}
    />
  );
}
