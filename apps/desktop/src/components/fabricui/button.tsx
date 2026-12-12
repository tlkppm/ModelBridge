import * as React from "react";

export type ButtonProps = React.ButtonHTMLAttributes<HTMLButtonElement> & {

  variant?: "primary" | "ghost" | "soft" | "danger";

  size?: "sm" | "md" | "lg";
};

export const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  { variant = "primary", size = "md", className, type = "button", ...props },
  ref,
) {
  const cls = ["fui-btn", `fui-btn--${variant}`, size !== "md" && `fui-btn--${size}`, className].filter(Boolean).join(" ");
  return <button ref={ref} type={type} className={cls} {...props} />;
});
