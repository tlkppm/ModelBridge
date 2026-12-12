import * as React from "react";
import { flushSync } from "react-dom";
import { setCount, popTag, removeTag } from "./badge-engine";

const useIsoLayoutEffect = typeof window !== "undefined" ? React.useLayoutEffect : React.useEffect;
const cx = (...c: (string | false | undefined)[]) => c.filter(Boolean).join(" ");

export type BadgeProps = React.HTMLAttributes<HTMLSpanElement> & {

  variant?: "default" | "solid" | "success" | "danger" | "outline";

  size?: "md" | "sm";

  dot?: boolean;

  busy?: boolean;
};

export function Badge({ variant = "default", size = "md", dot, busy, className, ...props }: BadgeProps) {
  return (
    <span
      className={cx("fui fui-badge badge", size === "sm" && "badge--sm", variant !== "default" && `badge--${variant}`, (dot || busy) && "badge--dot", busy && "badge--busy", className)}
      {...props}
    />
  );
}

export type BadgeCountProps = React.HTMLAttributes<HTMLSpanElement> & {

  count: number;

  children: React.ReactNode;
};

export function BadgeCount({ count, children, className, ...props }: BadgeCountProps) {
  const el = React.useRef<HTMLSpanElement>(null);

  const [first] = React.useState(count);
  const [html] = React.useState(() => ({ __html: first > 0 ? `<span>${first > 99 ? "99+" : first}</span>` : "" }));
  useIsoLayoutEffect(() => {
    const e = el.current!;
    if (e.dataset.n !== String(count)) setCount(e, count);
  }, [count]);
  return (
    <span className={cx("fui fui-badge badge-anchor", className)} {...props}>
      {children}
      <span ref={el} className="badge-count" aria-hidden="true" data-n={first} data-empty={first === 0 ? "" : undefined} dangerouslySetInnerHTML={html} />
    </span>
  );
}

const CLOSE = (
  <svg className="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M18.9991 19L5 5.00098" /><path d="M19 5L5.00092 18.999" /></svg>
);

export type TagProps = Omit<React.HTMLAttributes<HTMLSpanElement>, "children"> & {

  children: React.ReactNode;

  onRemove?: () => void;

  removeLabel?: string;

  popDelay?: number;
};

export function Tag({ children, onRemove, removeLabel, popDelay, className, ...props }: TagProps) {
  const el = React.useRef<HTMLSpanElement>(null);
  const removing = React.useRef(false);
  useIsoLayoutEffect(() => {
    const a = popTag(el.current!, popDelay ?? 0);
    return () => a?.cancel();
  }, []);
  return (
    <span ref={el} className={cx("fui fui-badge badge", className)} {...props}>
      {children}
      <button
        className="badge__remove"
        type="button"
        aria-label={removeLabel ?? `Remove ${typeof children === "string" ? children : ""}`.trim()}
        onClick={() => {
          if (removing.current) return;
          removing.current = true;
          removeTag(el.current!).then(() => {

            flushSync(() => onRemove?.());

            const t = el.current;
            removing.current = false;
            if (!t) return;
            t.getAnimations().forEach(a => a.cancel());
            t.style.pointerEvents = "";
          });
        }}
      >
        {CLOSE}
      </button>
    </span>
  );
}
