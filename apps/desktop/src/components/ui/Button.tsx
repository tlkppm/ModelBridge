import { forwardRef, type ButtonHTMLAttributes } from "react";
import { cva, type VariantProps } from "class-variance-authority";
import { Loader2 } from "lucide-react";
import { cn } from "../../shared/lib/cn";

const buttonVariants = cva(
  "inline-flex items-center justify-center gap-1.5 rounded-lg font-medium transition-colors duration-150 select-none whitespace-nowrap outline-none focus-visible:ring-2 focus-visible:ring-accent/50 disabled:pointer-events-none disabled:opacity-45 shrink-0",
  {
    variants: {
      variant: {
        default:
          "bg-surface text-primary border border-border-default hover:bg-hover hover:border-border-strong shadow-[var(--shadow-sm)]",
        primary:
          "bg-accent text-accent-foreground border border-transparent hover:bg-accent-hover shadow-[var(--shadow-sm)]",
        secondary:
          "bg-muted text-primary border border-border-subtle hover:bg-hover hover:border-border-default",
        ghost:
          "bg-transparent text-secondary border border-transparent hover:bg-hover hover:text-primary",
        danger:
          "bg-danger text-white border border-transparent hover:bg-danger/90 shadow-[var(--shadow-sm)]",
        "danger-ghost":
          "bg-transparent text-danger border border-transparent hover:bg-danger-soft",
        outline:
          "bg-transparent text-primary border border-border-default hover:bg-hover",
        link:
          "bg-transparent text-accent border border-transparent hover:underline px-0 h-auto",
      },
      size: {
        xs: "h-7 px-2.5 text-xs",
        sm: "h-8 px-3 text-xs",
        md: "h-9 px-3.5 text-[13px]",
        lg: "h-10 px-4 text-sm",
        icon: "h-8 w-8 p-0",
        "icon-sm": "h-7 w-7 p-0",
      },
    },
    defaultVariants: {
      variant: "default",
      size: "md",
    },
  },
);

export interface ButtonProps
  extends ButtonHTMLAttributes<HTMLButtonElement>,
    VariantProps<typeof buttonVariants> {
  loading?: boolean;
}

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  { className, variant, size, loading = false, disabled, children, type = "button", ...props },
  ref,
) {
  return (
    <button
      ref={ref}
      type={type}
      disabled={disabled || loading}
      className={cn(buttonVariants({ variant, size }), className)}
      {...props}
    >
      {loading && <Loader2 className="h-3.5 w-3.5 animate-spin shrink-0" />}
      {children}
    </button>
  );
});
