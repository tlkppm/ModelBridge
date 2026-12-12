import * as React from "react";

const cx = (...c: (string | false | undefined)[]) => c.filter(Boolean).join(" ");

export type FieldProps = React.HTMLAttributes<HTMLElement> & {

  as?: "label" | "div";
};

export const Field = React.forwardRef<HTMLElement, FieldProps>(function Field({ as = "label", className, ...props }, ref) {
  const Comp = as as "div";
  return <Comp ref={ref as React.Ref<any>} className={cx("fui fui-input field", className)} {...props} />;
});

export function FieldLabel({ className, htmlFor, ...props }: React.LabelHTMLAttributes<HTMLLabelElement>) {
  return htmlFor !== undefined
    ? <label className={cx("field__label", className)} htmlFor={htmlFor} {...props} />
    : <span className={cx("field__label", className)} {...props} />;
}

export function FieldHint({ className, ...props }: React.HTMLAttributes<HTMLSpanElement>) {
  return <span className={cx("field__hint", className)} {...props} />;
}

export function FieldError({ className, ...props }: React.HTMLAttributes<HTMLSpanElement>) {
  return <span className={cx("field__error", className)} {...props} />;
}

export function FieldSuccess({ className, ...props }: React.HTMLAttributes<HTMLSpanElement>) {
  return <span className={cx("field__success", className)} {...props} />;
}

export type InputProps = React.InputHTMLAttributes<HTMLInputElement>;

export const Input = React.forwardRef<HTMLInputElement, InputProps>(function Input({ className, ...props }, ref) {
  return <input ref={ref} className={cx("fui fui-input input", className)} {...props} />;
});

export const InputGroup = React.forwardRef<HTMLSpanElement, React.HTMLAttributes<HTMLSpanElement>>(function InputGroup({ className, ...props }, ref) {
  return <span ref={ref} className={cx("fui fui-input input", className)} {...props} />;
});

export const InputGroupInput = React.forwardRef<HTMLInputElement, InputProps>(function InputGroupInput({ className, ...props }, ref) {
  return <input ref={ref} className={cx("input__el", className)} {...props} />;
});

function strength(v: string) {
  const checks: [boolean, string][] = [
    [v.length >= 8, "Use at least 8 characters."],
    [v.length >= 12, "Longer is stronger: aim for 12 or more."],
    [/[a-z]/.test(v) && /[A-Z]/.test(v), "Mix in a capital letter."],
    [/[\d\W_]/.test(v), "Add a number or a symbol."],
  ];
  const score = v ? Math.max(1, checks.filter(c => c[0]).length) : 0;
  const words = ["", "Weak.", "Fair.", "Good.", "Strong."];
  const tip = !v ? "At least 12 characters." : score === 4 ? "Nicely done." : checks.find(c => !c[0])![1];
  return { score, word: words[score], tip };
}

export type PasswordStrengthProps = React.HTMLAttributes<HTMLDivElement> & {

  value: string;
};

export function PasswordStrength({ value, className, ...props }: PasswordStrengthProps) {
  const { score, word, tip } = strength(value);
  return (
    <div className={cx("fui fui-input strength", className)} data-score={score} aria-live="polite" {...props}>
      <div className="strength__bar" aria-hidden="true"><i></i><i></i><i></i><i></i></div>
      <div className="strength__text"><span className="strength__word">{word}</span> <span className="strength__tip">{tip}</span></div>
    </div>
  );
}
