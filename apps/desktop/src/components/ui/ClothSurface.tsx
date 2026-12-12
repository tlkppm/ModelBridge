import {
  forwardRef,
  useLayoutEffect,
  useRef,
  type HTMLAttributes,
  type ReactNode,
} from "react";
import { ClothDrop } from "../fabricui/cloth-drop";
import { cn } from "../../shared/lib/cn";

export interface ClothSurfaceProps extends HTMLAttributes<HTMLDivElement> {
  mode?: "drop" | "pop";
  bodyClassName?: string;
  innerClassName?: string;
  bodyProps?: HTMLAttributes<HTMLDivElement>;
  children: ReactNode;
}

export const ClothSurface = forwardRef<HTMLDivElement, ClothSurfaceProps>(function ClothSurface(
  { mode = "drop", className, bodyClassName, innerClassName, bodyProps, children, ...props },
  ref,
) {
  const rootRef = useRef<HTMLDivElement | null>(null);
  const bodyRef = useRef<HTMLDivElement | null>(null);
  const innerRef = useRef<HTMLDivElement | null>(null);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  const setRoot = (node: HTMLDivElement | null) => {
    rootRef.current = node;
    if (typeof ref === "function") ref(node);
    else if (ref) ref.current = node;
  };

  useLayoutEffect(() => {
    const root = rootRef.current;
    const body = bodyRef.current;
    const inner = innerRef.current;
    const stage = stageRef.current;
    const canvas = canvasRef.current;
    if (!root || !body || !inner || !stage || !canvas) return;

    const veil = new ClothDrop({
      root,
      body,
      inner,
      stage,
      canvas,
      onHidden: () => {},
      tuck: 0,
    });

    const revealGuard = window.setTimeout(() => {
      if (!root.hasAttribute("data-visible")) {
        root.setAttribute("data-visible", "");
        root.removeAttribute("data-cloth");
      }
    }, 500);

    try {
      if (mode === "pop") {
        void veil.pop();
      } else {
        void veil.show();
      }
    } catch {
      root.setAttribute("data-visible", "");
      root.removeAttribute("data-cloth");
    }

    return () => {
      window.clearTimeout(revealGuard);
      veil.destroy();
    };
  }, [mode]);

  return (
    <div
      ref={setRoot}
      data-cloth-mode={mode}
      className={cn("fui fui-cloth", className)}
      {...props}
    >
      <div
        ref={bodyRef}
        {...bodyProps}
        className={cn("fui-cloth__body", bodyClassName, bodyProps?.className)}
      >
        <div ref={innerRef} className={cn("fui-cloth__inner", innerClassName)}>
          {children}
        </div>
      </div>
      <div ref={stageRef} className="cloth fui-cloth__stage" aria-hidden="true">
        <canvas ref={canvasRef} />
      </div>
    </div>
  );
});
