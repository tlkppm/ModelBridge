import type { HTMLAttributes } from "react";
import { cn } from "../../shared/lib/cn";
import { Badge as FabricBadge } from "../fabricui/badge";

export interface BadgeProps extends HTMLAttributes<HTMLSpanElement> {
  variant?: "neutral" | "accent" | "success" | "warning" | "danger" | "outline";
  size?: "sm" | "md";
}

export function Badge({ className, variant = "neutral", size = "sm", ...props }: BadgeProps) {
  const fabricVariant =
    variant === "accent"
      ? "solid"
      : variant === "neutral" || variant === "warning"
        ? "default"
        : variant;
  return (
    <FabricBadge
      variant={fabricVariant}
      size={size}
      className={cn(
        variant === "warning" && "bg-warning-soft text-warning",
        className,
      )}
      {...props}
    />
  );
}
