import {
  forwardRef,
  useState,
  type InputHTMLAttributes,
  type ReactNode,
  type TextareaHTMLAttributes,
} from "react";
import { Eye, EyeOff } from "lucide-react";
import { cn } from "../../shared/lib/cn";

export interface InputProps extends InputHTMLAttributes<HTMLInputElement> {
  mono?: boolean;
  invalid?: boolean;
}

export const Input = forwardRef<HTMLInputElement, InputProps>(function Input(
  { className, mono = false, invalid = false, ...props },
  ref,
) {
  return (
    <input
      ref={ref}
      className={cn(
        "h-9.5 w-full rounded-lg border bg-muted px-3 text-[13.5px] text-primary placeholder:text-subtle transition-colors outline-none",
        "border-border-default hover:border-border-strong focus:border-accent focus:ring-2 focus:ring-accent/25",
        "disabled:cursor-not-allowed disabled:opacity-50",
        mono && "font-mono text-[12.5px]",
        invalid && "border-danger focus:border-danger focus:ring-danger/25",
        className,
      )}
      {...props}
    />
  );
});

export interface SecretInputProps extends Omit<InputProps, "type"> {
  showLabel?: string;
  hideLabel?: string;
}

export const SecretInput = forwardRef<HTMLInputElement, SecretInputProps>(
  function SecretInput({ className, mono = true, showLabel, hideLabel, disabled, ...props }, ref) {
    const [visible, setVisible] = useState(false);
    const toggleLabel = visible ? (hideLabel ?? t("隐藏")) : (showLabel ?? t("显示"));

    return (
      <div className="relative flex w-full items-center">
        <Input
          ref={ref}
          type={visible ? "text" : "password"}
          mono={mono}
          disabled={disabled}
          className={cn("pr-9", className)}
          {...props}
        />
        <button
          type="button"
          disabled={disabled}
          aria-label={toggleLabel}
          title={toggleLabel}
          onClick={() => setVisible((prev) => !prev)}
          className="absolute right-1.5 flex h-7 w-7 items-center justify-center rounded-md text-subtle transition-colors hover:bg-hover hover:text-primary disabled:pointer-events-none disabled:opacity-45"
        >
          {visible ? <EyeOff className="h-3.5 w-3.5" /> : <Eye className="h-3.5 w-3.5" />}
        </button>
      </div>
    );
  },
);

export interface TextareaProps extends TextareaHTMLAttributes<HTMLTextAreaElement> {
  mono?: boolean;
  invalid?: boolean;
}

export const Textarea = forwardRef<HTMLTextAreaElement, TextareaProps>(function Textarea(
  { className, mono = false, invalid = false, ...props },
  ref,
) {
  return (
    <textarea
      ref={ref}
      className={cn(
        "w-full rounded-lg border bg-muted px-3 py-2 text-[13.5px] text-primary placeholder:text-subtle transition-colors outline-none resize-y",
        "border-border-default hover:border-border-strong focus:border-accent focus:ring-2 focus:ring-accent/25",
        "disabled:cursor-not-allowed disabled:opacity-50",
        mono && "font-mono text-[12.5px]",
        invalid && "border-danger focus:border-danger focus:ring-danger/25",
        className,
      )}
      {...props}
    />
  );
});

export interface FormFieldProps {
  label: ReactNode;
  htmlFor?: string;
  required?: boolean;
  hint?: ReactNode;
  error?: ReactNode;
  action?: ReactNode;
  className?: string;
  children: ReactNode;
}

export function FormField({
  label,
  htmlFor,
  required = false,
  hint,
  error,
  action,
  className,
  children,
}: FormFieldProps) {
  return (
    <div className={cn("flex flex-col gap-1.5 min-w-0", className)}>
      <div className="flex items-center justify-between gap-2">
        <label
          htmlFor={htmlFor}
          className="text-[13px] font-medium text-secondary select-none flex items-center gap-1"
        >
          <span>{label}</span>
          {required && <span className="text-danger">*</span>}
        </label>
        {action}
      </div>
      {children}
      {error ? (
        <p className="text-xs text-danger">{error}</p>
      ) : hint ? (
        <p className="text-xs text-subtle leading-relaxed">{hint}</p>
      ) : null}
    </div>
  );
}
