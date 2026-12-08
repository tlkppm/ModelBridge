import type { HTMLAttributes } from "react";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "../../shared/lib/cn";

const badgeVariants = cva(
  "inline-flex items-center gap-1 rounded-full font-medium whitespace-nowrap border tabular-nums",
  {
    variants: {
      variant: {
        neutral: "bg-elevated/85 text-secondary border-border-default",
        accent: "bg-accent-soft text-accent border-accent/25",
        success: "bg-success-soft text-success border-success/25",
        warning: "bg-warning-soft text-warning border-warning/25",
        danger: "bg-danger-soft text-danger border-danger/25",
        outline: "bg-transparent text-secondary border-border-default",
      },
      size: {
        sm: "px-2 py-0.5 text-[11.5px] leading-4",
        md: "px-2.5 py-0.5 text-xs leading-5",
      },
    },
    defaultVariants: {
      variant: "neutral",
      size: "sm",
    },
  },
);

export interface BadgeProps
  extends HTMLAttributes<HTMLSpanElement>,
    VariantProps<typeof badgeVariants> {}

export function Badge({ className, variant, size, ...props }: BadgeProps) {
  return <span className={cn(badgeVariants({ variant, size }), className)} {...props} />;
}
