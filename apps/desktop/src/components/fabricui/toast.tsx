import * as React from "react";
import { mount } from "./mount";
import { Toaster as ToasterEngine, agent as agentToast } from "./toast-engine";

const useIsoLayoutEffect = typeof window !== "undefined" ? React.useLayoutEffect : React.useEffect;

export type ToastKind = "success" | "error" | "info" | "warning";

export type ToastOptions = {
  title: string;
  description?: string;

  kind?: ToastKind;

  action?: { label: string; onClick?: () => void };

  duration?: number;
};

export type ToastHandle = ReturnType<ToasterEngine["show"]>;

export type AgentState = "working" | "waiting" | "done" | "failed";

export type AgentStep = {
  title?: string;
  description?: string;
  state?: AgentState;

  progress?: number;

  actions?: { label: string; look?: "primary" | "ghost" | "soft" | "danger"; onClick?: (h: AgentToast) => void }[];

  expire?: number;
};

export type AgentToast = {
  step: (s: AgentStep) => AgentToast;
  dismiss: () => void;
  readonly gone: boolean;
};

const toasters: ToasterEngine[] = [];

function current() {
  const t = toasters[toasters.length - 1];
  if (!t && import.meta.env.DEV) console.warn("toast(): no <Toaster /> on the page");
  return t;
}

export function toast(options: ToastOptions): ToastHandle | undefined {
  return current()?.show(options);
}
toast.success = (title: string, o: Omit<ToastOptions, "title" | "kind"> = {}) => toast({ ...o, title, kind: "success" });
toast.error = (title: string, o: Omit<ToastOptions, "title" | "kind"> = {}) => toast({ ...o, title, kind: "error" });
toast.info = (title: string, o: Omit<ToastOptions, "title" | "kind"> = {}) => toast({ ...o, title, kind: "info" });
toast.warning = (title: string, o: Omit<ToastOptions, "title" | "kind"> = {}) => toast({ ...o, title, kind: "warning" });

toast.dismiss = (handle: ToastHandle | undefined) => { if (handle) current()?.dismiss(handle); };

toast.agent = (s: { title: string; description?: string; state?: AgentState; progress?: number }): AgentToast | undefined => {
  const t = current();
  return t ? (agentToast(t, s) as AgentToast) : undefined;
};

export type ToasterProps = {

  max?: number;

  duration?: number;
  className?: string;
};

export function Toaster({ max = 3, duration = 4000, className }: ToasterProps) {
  const list = React.useRef<HTMLOListElement>(null);
  useIsoLayoutEffect(() => {
    const m = mount(() => new ToasterEngine(list.current!, { max, duration }));
    toasters.push(m.instance);
    return () => {
      const i = toasters.indexOf(m.instance);
      if (i >= 0) toasters.splice(i, 1);
      m.dispose();
      list.current?.replaceChildren();
    };
  }, [max, duration]);
  return (
    <ol ref={list} className={["fui fui-toast toasts", className].filter(Boolean).join(" ")} aria-live="polite" aria-label="Notifications" />
  );
}
