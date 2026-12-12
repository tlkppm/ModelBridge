import {
  cloneElement,
  createContext,
  useContext,
  useState,
  type ComponentProps,
  type HTMLProps,
  type KeyboardEvent,
  type ReactElement,
  type ReactNode,
} from "react";
import {
  autoUpdate,
  flip,
  FloatingFocusManager,
  FloatingPortal,
  offset,
  shift,
  size,
  useClick,
  useDismiss,
  useFloating,
  useInteractions,
  useMergeRefs,
  useRole,
} from "@floating-ui/react";
import { cn } from "../../shared/lib/cn";
import { ClothSurface } from "./ClothSurface";

type PopoverProps = {
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  children: ReactNode;
  role?: "dialog" | "menu" | "listbox";
  align?: "start" | "end";
  sideOffset?: number;
  manual?: boolean;
};

function usePopover({
  open,
  onOpenChange,
  role = "dialog",
  align = "start",
  sideOffset = 6,
  manual,
}: PopoverProps) {
  const [ownOpen, setOwnOpen] = useState(false);
  const floating = useFloating({
    open: open ?? ownOpen,
    onOpenChange(next) {
      setOwnOpen(next);
      onOpenChange?.(next);
    },
    placement: `bottom-${align}`,
    whileElementsMounted: autoUpdate,
    middleware: [
      offset(sideOffset),
      flip({ padding: 8 }),
      shift({ padding: 8 }),
      size({
        padding: 8,
        apply({ elements, rects, availableHeight }) {
          elements.floating.style.setProperty("--trigger-width", `${rects.reference.width}px`);
          elements.floating.style.setProperty("--available-height", `${Math.max(0, availableHeight)}px`);
        },
      }),
    ],
  });
  const interactions = useInteractions([
    useClick(floating.context, { enabled: !manual }),
    useDismiss(floating.context, { bubbles: false }),
    useRole(floating.context, { role }),
  ]);
  return { ...floating, ...interactions, role };
}

const PopoverContext = createContext<ReturnType<typeof usePopover> | null>(null);

export function Popover(props: PopoverProps) {
  const popover = usePopover(props);
  return <PopoverContext.Provider value={popover}>{props.children}</PopoverContext.Provider>;
}

export function PopoverTrigger({
  children,
}: {
  children: ReactElement<HTMLProps<HTMLElement>>;
  asChild: true;
}) {
  const { refs, getReferenceProps, context, role } = useContext(PopoverContext)!;
  const ref = useMergeRefs([refs.setReference, children.props.ref]);
  return cloneElement(children, {
    ...getReferenceProps({
      ...children.props,
      onKeyDown(event: KeyboardEvent<HTMLElement>) {
        children.props.onKeyDown?.(event);
        if (role !== "dialog" && ["ArrowDown", "ArrowUp"].includes(event.key)) {
          event.preventDefault();
          context.onOpenChange(true);
        }
      },
    }),
    ref,
  });
}

export function PopoverClose({ onClick, ...props }: ComponentProps<"button">) {
  const { context } = useContext(PopoverContext)!;
  return (
    <button
      type="button"
      {...props}
      onClick={(event) => {
        onClick?.(event);
        if (!event.defaultPrevented) context.onOpenChange(false);
      }}
    />
  );
}

export function PopoverContent({
  className,
  portalClassName,
  preserveInputFocus,
  children,
  ...props
}: ComponentProps<"div"> & {
  portalClassName?: string;
  preserveInputFocus?: boolean;
}) {
  const { context, refs, floatingStyles, getFloatingProps, placement, role } = useContext(PopoverContext)!;
  if (!context.open) return null;
  const mode = placement.startsWith("top") ? "pop" : "drop";
  return (
    <FloatingPortal>
      <FloatingFocusManager
        context={context}
        modal={false}
        initialFocus={preserveInputFocus ? -1 : 0}
        returnFocus={!preserveInputFocus}
      >
        <ClothSurface
          ref={refs.setFloating}
          mode={mode}
          style={floatingStyles}
          className={cn("fui-popover z-[150] outline-none", portalClassName)}
          bodyClassName={cn(
            "max-h-[var(--available-height)] overflow-y-auto bg-[var(--fabric-panel)] p-3",
            className,
          )}
          {...getFloatingProps({
            ...props,
            onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
              props.onKeyDown?.(event);
              if (event.defaultPrevented || role === "dialog") return;
              const items = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>("button:enabled"));
              const index = items.indexOf(document.activeElement as HTMLButtonElement);
              const next = { ArrowUp: index - 1, ArrowDown: index + 1, Home: 0, End: items.length - 1 }[event.key];
              if (next === undefined || !items.length) return;
              event.preventDefault();
              items[(next + items.length) % items.length].focus();
            },
          })}
        >
          {children}
        </ClothSurface>
      </FloatingFocusManager>
    </FloatingPortal>
  );
}
