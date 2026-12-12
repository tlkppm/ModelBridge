import * as React from "react";
import { mount } from "./mount";
import { Switch as SwitchEngine } from "./switch-engine";

const engines = new WeakMap<HTMLButtonElement, SwitchEngine>();

const useIsoLayoutEffect = typeof window !== "undefined" ? React.useLayoutEffect : React.useEffect;

export type SwitchProps = Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, "onChange" | "defaultChecked"> & {

  checked?: boolean;

  defaultChecked?: boolean;

  onCheckedChange?: (checked: boolean) => void;
};

export function Switch({ checked, defaultChecked = false, onCheckedChange, className, ...props }: SwitchProps) {
  const el = React.useRef<HTMLButtonElement>(null);
  const onChange = React.useRef(onCheckedChange);
  const controlled = React.useRef(checked);
  useIsoLayoutEffect(() => { onChange.current = onCheckedChange; controlled.current = checked; });

  useIsoLayoutEffect(() => {
    const m = mount(() => new SwitchEngine(el.current!, {
      onChange: on => {
        onChange.current?.(on);

        setTimeout(() => {
          const want = controlled.current;
          if (want !== undefined && want !== on && el.current) el.current.setAttribute("aria-checked", String(want));
        });
      },
    }));
    engines.set(el.current!, m.instance);
    const e = el.current!;
    return () => { m.dispose(); engines.delete(e); };
  }, []);

  React.useEffect(() => {
    const e = el.current!;
    if (checked !== undefined && e.getAttribute("aria-checked") !== String(checked)) e.setAttribute("aria-checked", String(checked));
  }, [checked]);

  return (
    <button
      ref={el}
      type="button"
      role="switch"
      aria-checked={checked ?? defaultChecked}
      className={["fui fui-switch switch", className].filter(Boolean).join(" ")}
      {...props}
    >
      <span className="switch__knob" />
    </button>
  );
}

export function SwitchRow({ className, onClick, ...props }: React.HTMLAttributes<HTMLDivElement>) {
  return (
    <div
      data-switch-row=""
      className={["fui fui-switch", className].filter(Boolean).join(" ")}
      onClick={e => {
        onClick?.(e);
        const sw = e.currentTarget.querySelector<HTMLButtonElement>(".switch");
        if (!sw || sw.contains(e.target as Node)) return;
        if (engines.get(sw)?.dragged) return;
        sw.click();
      }}
      {...props}
    />
  );
}
