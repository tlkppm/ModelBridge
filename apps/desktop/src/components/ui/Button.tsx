import { forwardRef, type ButtonHTMLAttributes } from "react";
import { Loader2 } from "lucide-react";
import { cn } from "../../shared/lib/cn";
import { Button as FabricButton } from "../fabricui/button";

const variants = {
  default: "soft",
  primary: "primary",
  secondary: "soft",
  ghost: "ghost",
  danger: "danger",
  "danger-ghost": "danger",
  outline: "ghost",
  link: "ghost",
} as const;

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: keyof typeof variants;
  size?: "xs" | "sm" | "md" | "lg" | "icon" | "icon-sm";
  loading?: boolean;
}

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  { className, variant = "default", size = "md", loading = false, disabled, children, ...props },
  ref,
) {
  return (
    <FabricButton
      ref={ref}
      variant={variants[variant]}
      size={size === "xs" || size === "icon-sm" ? "sm" : size === "icon" ? "md" : size}
      disabled={disabled || loading}
      aria-busy={loading || undefined}
      className={cn(
        variant === "outline" && "shadow-[var(--fabric-edge)]",
        variant === "danger-ghost" && "bg-transparent hover:bg-danger-soft",
        variant === "link" && "h-auto bg-transparent px-0 text-primary underline-offset-4 hover:underline",
        size === "icon" && "size-9 p-0",
        size === "icon-sm" && "size-7.5 p-0",
        size === "xs" && "h-7 px-2.5 text-xs",
        className,
      )}
      {...props}
    >
      {loading && <Loader2 className="h-3.5 w-3.5 animate-spin shrink-0" />}
      {children}
    </FabricButton>
  );
});
