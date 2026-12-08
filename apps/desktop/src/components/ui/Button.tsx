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
          "bg-elevated text-primary border border-border-default hover:bg-hover hover:border-border-strong shadow-[var(--shadow-sm)]",
        primary:
          "bg-accent text-accent-foreground border border-transparent hover:bg-accent-hover shadow-[var(--shadow-sm)]",
        secondary:
          "bg-surface text-primary border border-border-default hover:bg-hover hover:border-border-strong",
        ghost:
          "bg-transparent text-secondary border border-transparent hover:bg-hover hover:text-primary",
        danger:
          "bg-danger text-white border border-transparent hover:bg-danger/90 shadow-[var(--shadow-sm)]",
        "danger-ghost":
          "bg-transparent text-danger border border-transparent hover:bg-danger-soft",
        outline:
          "bg-transparent text-primary border border-border-default hover:bg-hover hover:border-border-strong",
        link:
          "bg-transparent text-accent border border-transparent hover:underline px-0 h-auto",
      },
      size: {
        xs: "h-7.5 px-2.5 text-xs",
        sm: "h-8.5 px-3 text-[13px]",
        md: "h-9.5 px-3.5 text-[13.5px]",
        lg: "h-10.5 px-4 text-sm",
        icon: "h-9 w-9 p-0",
        "icon-sm": "h-7.5 w-7.5 p-0",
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
