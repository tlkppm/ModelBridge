import { cloneElement, useState, type HTMLProps, type ReactElement, type ReactNode } from "react";
import {
  autoUpdate,
  flip,
  FloatingDelayGroup,
  FloatingPortal,
  offset,
  shift,
  useDelayGroup,
  useDismiss,
  useFloating,
  useFocus,
  useHover,
  useInteractions,
  useMergeRefs,
  useRole,
} from "@floating-ui/react";
import { cn } from "../../shared/lib/cn";

export function TooltipProvider({ children }: { children: ReactNode }) {
  return <FloatingDelayGroup delay={{ open: 260, close: 120 }}>{children}</FloatingDelayGroup>;
}

export interface TooltipProps {
  content: ReactNode;
  children: ReactElement<HTMLProps<HTMLElement>>;
  side?: "top" | "right" | "bottom" | "left";
  align?: "start" | "center" | "end";
  className?: string;
}

export function Tooltip({
  content,
  children,
  side = "top",
  align = "center",
  className,
}: TooltipProps) {
  const [open, setOpen] = useState(false);
  const { context, refs, floatingStyles, placement } = useFloating({
    open,
    onOpenChange: setOpen,
    placement: align === "center" ? side : `${side}-${align}`,
    middleware: [offset(6), flip(), shift({ padding: 8 })],
    whileElementsMounted: autoUpdate,
    transform: false,
  });
  const { delay } = useDelayGroup(context);
  const { getReferenceProps, getFloatingProps } = useInteractions([
    useHover(context, { delay, move: false }),
    useFocus(context),
    useDismiss(context),
    useRole(context, { role: "tooltip" }),
  ]);
  const ref = useMergeRefs([refs.setReference, children.props.ref]);

  if (!content) return children;

  return (
    <>
      {cloneElement(children, { ...getReferenceProps(children.props), ref })}
      {open && (
        <FloatingPortal>
          <div
            ref={refs.setFloating}
            style={floatingStyles}
            data-side={placement.split("-")[0]}
            data-state="open"
            className={cn("fui fui-tooltip tip z-[200] max-w-xs", className)}
            {...getFloatingProps()}
          >
            {content}
          </div>
        </FloatingPortal>
      )}
    </>
  );
}
