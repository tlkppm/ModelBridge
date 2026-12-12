import * as React from "react";
import { mount } from "./mount";
import { TextareaGrip } from "./textarea-grip";

const cx = (...c: (string | false | undefined)[]) => c.filter(Boolean).join(" ");

const useIsoLayoutEffect = typeof window !== "undefined" ? React.useLayoutEffect : React.useEffect;

function grow(t: HTMLTextAreaElement, animate = true) {
  const from = t.offsetHeight;
  t.style.transition = "none";
  t.style.height = "auto";
  const to = Math.min(t.scrollHeight, parseFloat(getComputedStyle(t).maxHeight) || Infinity);
  t.style.height = from + "px";
  void t.offsetHeight;
  t.style.transition = animate ? "" : "none";
  t.style.height = to + "px";
}

function count(t: HTMLTextAreaElement, max: number) {
  const out = document.getElementById(t.getAttribute("aria-describedby") || "");
  const n = [...t.value].length;
  if (out) {
    out.textContent = `${n} / ${max}`;
    out.toggleAttribute("data-near", n >= max * 0.9 && n <= max);
    out.toggleAttribute("data-over", n > max);
  }

  if (n > max) {
    if (!("overMax" in t.dataset)) t.dataset.overMax = t.getAttribute("aria-invalid") ?? "";
    t.setAttribute("aria-invalid", "true");
  } else if ("overMax" in t.dataset) {
    const was = t.dataset.overMax;
    delete t.dataset.overMax;
    if (was) t.setAttribute("aria-invalid", was); else t.removeAttribute("aria-invalid");
  }
}

export type TextareaProps = React.TextareaHTMLAttributes<HTMLTextAreaElement> & {

  autoGrow?: boolean;

  max?: number;

  resizable?: boolean;
};

function Grip({ grip }: { grip: React.Ref<HTMLSpanElement> }) {
  const id = "fui-grip-" + React.useId().replace(/[^a-zA-Z0-9_-]/g, "");
  return (
    <span ref={grip} className="textarea__grip" aria-hidden="true">
      <svg viewBox="0 0 20 20" width="20" height="20">
        <filter id={id} filterUnits="userSpaceOnUse" x="-10" y="-20" width="40" height="50">
          <feGaussianBlur in="SourceGraphic" stdDeviation="1.1" result="blur" />
          <feColorMatrix in="blur" values="1 0 0 0 0  0 1 0 0 0  0 0 1 0 0  0 0 0 12 -4" />
        </filter>
        <g filter={`url(#${id})`} fill="currentColor">
          <circle cx="14" cy="8" r="1.9" />
          <circle cx="14" cy="14" r="1.9" />
          <circle cx="8" cy="14" r="1.9" />
        </g>
      </svg>
    </span>
  );
}

export const Textarea = React.forwardRef<HTMLTextAreaElement, TextareaProps>(function Textarea(
  { autoGrow = false, max, resizable = true, rows, className, ...props },
  ref,
) {
  const el = React.useRef<HTMLTextAreaElement>(null);
  const grip = React.useRef<HTMLSpanElement>(null);
  React.useImperativeHandle(ref, () => el.current!);
  const withGrip = resizable && !autoGrow;

  useIsoLayoutEffect(() => {
    if (!withGrip) return;
    const m = mount(() => new TextareaGrip(el.current!, grip.current!));
    return () => m.dispose();
  }, [withGrip]);

  useIsoLayoutEffect(() => {
    const t = el.current!;
    const m = mount(() => {
      if (autoGrow) {
        grow(t, false);
        t.addEventListener("input", () => grow(t));
      }
      if (max !== undefined) {
        t.addEventListener("input", () => count(t, max));
        count(t, max);
      }
    });
    return () => m.dispose();
  }, [autoGrow, max]);

  const first = React.useRef(true);
  React.useEffect(() => {
    if (first.current) { first.current = false; return; }
    const t = el.current!;
    if (autoGrow) grow(t);
    if (max !== undefined) count(t, max);
  }, [props.value, autoGrow, max]);

  const box = (
    <textarea
      ref={el}
      className={cx("fui fui-input input", className)}
      data-autogrow={autoGrow ? "" : undefined}
      rows={rows ?? (autoGrow ? 1 : undefined)}
      data-max={max}
      {...props}
    />
  );
  if (!withGrip) return box;
  return (
    <span className="fui fui-input textarea" data-disabled={props.disabled ? "" : undefined}>
      {box}
      <Grip grip={grip} />
    </span>
  );
});

export function FieldFoot({ className, ...props }: React.HTMLAttributes<HTMLDivElement>) {
  return <div className={cx("field__foot", className)} {...props} />;
}

export function FieldCount({ className, ...props }: Omit<React.HTMLAttributes<HTMLSpanElement>, "children">) {
  return <span className={cx("field__count", className)} aria-live="polite" {...props} />;
}
