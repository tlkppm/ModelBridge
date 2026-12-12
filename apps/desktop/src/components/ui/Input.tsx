import {
  forwardRef,
  useState,
  type InputHTMLAttributes,
  type ReactNode,
  type TextareaHTMLAttributes,
} from "react";
import { Eye, EyeOff } from "lucide-react";
import { cn } from "../../shared/lib/cn";
import { Field, FieldLabel, Input as FabricInput } from "../fabricui/input";
import { Textarea as FabricTextarea } from "../fabricui/textarea";

export interface InputProps extends InputHTMLAttributes<HTMLInputElement> {
  mono?: boolean;
  invalid?: boolean;
}

export const Input = forwardRef<HTMLInputElement, InputProps>(function Input(
  { className, mono = false, invalid = false, ...props },
  ref,
) {
  return (
    <FabricInput
      ref={ref}
      aria-invalid={invalid || undefined}
      className={cn("w-full", mono && "font-mono text-[12.5px]", className)}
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
          className="absolute right-1.5 flex h-7 w-7 items-center justify-center rounded-[10px] text-subtle transition-colors hover:bg-hover hover:text-primary disabled:pointer-events-none disabled:opacity-45"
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
    <FabricTextarea
      ref={ref}
      aria-invalid={invalid || undefined}
      className={cn("w-full", mono && "font-mono text-[12.5px]", className)}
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
    <Field as="div" className={cn("min-w-0", className)}>
      <div className="flex items-center justify-between gap-2">
        <FieldLabel
          htmlFor={htmlFor}
          className="text-[13px] font-medium text-secondary select-none flex items-center gap-1"
        >
          <span>{label}</span>
          {required && <span className="text-danger">*</span>}
        </FieldLabel>
        {action}
      </div>
      {children}
      {error ? (
        <p className="text-xs text-danger">{error}</p>
      ) : hint ? (
        <p className="text-xs text-subtle leading-relaxed">{hint}</p>
      ) : null}
    </Field>
  );
}
