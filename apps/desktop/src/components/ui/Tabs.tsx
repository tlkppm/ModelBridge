import { createContext, useContext, useId, useLayoutEffect, useRef, type ReactNode } from "react";
import { GooSlide } from "../fabricui/goo-slide";
import { cn } from "../../shared/lib/cn";

type TabsProps = {
  value: string;
  onValueChange: (value: string) => void;
  className?: string;
  children: ReactNode;
  panelId?: string;
};

type Variant = "segmented" | "underline";

const TabsContext = createContext<(Pick<TabsProps, "value" | "onValueChange" | "panelId"> & { id: string }) | null>(null);

export function Tabs({ value, onValueChange, className, children, panelId }: TabsProps) {
  const id = useId();
  return (
    <TabsContext.Provider value={{ id, value, onValueChange, panelId }}>
      <div className={className}>{children}</div>
    </TabsContext.Provider>
  );
}

export function TabsList({
  className,
  variant = "segmented",
  children,
}: {
  variant?: Variant;
  children: ReactNode;
  className?: string;
}) {
  const { value } = useContext(TabsContext)!;
  const list = useRef<HTMLDivElement>(null);
  const slider = useRef<GooSlide | null>(null);

  useLayoutEffect(() => {
    const root = list.current!;
    const slide = new GooSlide(root.querySelector<HTMLElement>(".tabs__indicator")!);
    slider.current = slide;
    const observer = new ResizeObserver(() => {
      const active = root.querySelector<HTMLElement>('[aria-selected="true"]');
      if (active?.offsetWidth) slide.to(active, true);
    });
    observer.observe(root);
    root.querySelectorAll('[role="tab"]').forEach((tab) => observer.observe(tab));
    return () => {
      observer.disconnect();
      if (slide.raf) cancelAnimationFrame(slide.raf);
      slider.current = null;
    };
  }, [variant]);

  useLayoutEffect(() => {
    const active = list.current?.querySelector<HTMLElement>('[aria-selected="true"]');
    if (active?.offsetWidth) slider.current?.to(active);
  }, [value, variant]);

  return (
    <div
      ref={list}
      role="tablist"
      data-variant={variant}
      className={cn(
        "fui fui-tabs tabs__list inline-flex max-w-full",
        variant === "underline" && "bg-transparent shadow-none p-0",
        className,
      )}
      onKeyDown={(event) => {
        const tabs = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>('[role="tab"]:enabled'));
        const index = tabs.indexOf(event.target as HTMLButtonElement);
        if (index < 0) return;
        const next = { ArrowLeft: index - 1, ArrowRight: index + 1, Home: 0, End: tabs.length - 1 }[event.key];
        if (next === undefined) return;
        event.preventDefault();
        const target = tabs[(next + tabs.length) % tabs.length];
        target.focus();
        target.click();
      }}
    >
      <span
        aria-hidden="true"
        className={cn(
          "tabs__indicator",
          variant === "underline" && "rounded-none border-b-2 border-accent bg-transparent shadow-none",
        )}
      />
      {children}
    </div>
  );
}

export function TabsTrigger({
  value,
  variant,
  className,
  children,
}: {
  value: string;
  variant?: Variant;
  className?: string;
  children: ReactNode;
}) {
  const tabs = useContext(TabsContext)!;
  const active = value === tabs.value;
  return (
    <button
      id={`${tabs.id}-tab-${value}`}
      role="tab"
      type="button"
      aria-selected={active}
      aria-controls={tabs.panelId ?? `${tabs.id}-panel-${value}`}
      tabIndex={active ? 0 : -1}
      className={cn(
        "tab gap-1.5 whitespace-nowrap text-[13px] font-medium",
        variant === "underline" && "h-10 rounded-none data-[selected=true]:text-primary",
        className,
      )}
      onClick={() => {
        if (!active) tabs.onValueChange(value);
      }}
    >
      {children}
    </button>
  );
}

export function TabsContent({
  value,
  className,
  children,
}: {
  value: string;
  className?: string;
  children: ReactNode;
}) {
  const tabs = useContext(TabsContext)!;
  return (
    <div
      role="tabpanel"
      id={`${tabs.id}-panel-${value}`}
      aria-labelledby={`${tabs.id}-tab-${value}`}
      tabIndex={0}
      hidden={value !== tabs.value}
      className={cn("outline-none", className)}
    >
      {value === tabs.value && children}
    </div>
  );
}

export function SegmentedGroup({
  activeKey,
  ariaLabel,
  className,
  children,
}: {
  activeKey: string;
  ariaLabel?: string;
  className?: string;
  children: ReactNode;
}) {
  const groupRef = useRef<HTMLDivElement>(null);
  const sliderRef = useRef<GooSlide | null>(null);

  useLayoutEffect(() => {
    const root = groupRef.current!;
    const slide = new GooSlide(root.querySelector<HTMLElement>(".tabs__indicator")!);
    sliderRef.current = slide;
    const sync = (instant: boolean) => {
      const active = root.querySelector<HTMLElement>('[aria-pressed="true"]');
      if (active?.offsetWidth) slide.to(active, instant);
    };
    const observer = new ResizeObserver(() => sync(true));
    observer.observe(root);
    root.querySelectorAll("button").forEach((button) => observer.observe(button));
    sync(true);
    return () => {
      observer.disconnect();
      if (slide.raf) cancelAnimationFrame(slide.raf);
      sliderRef.current = null;
    };
  }, []);

  useLayoutEffect(() => {
    const active = groupRef.current?.querySelector<HTMLElement>('[aria-pressed="true"]');
    if (active?.offsetWidth) sliderRef.current?.to(active);
  }, [activeKey]);

  return (
    <div
      ref={groupRef}
      role="group"
      aria-label={ariaLabel}
      className={cn("fui fui-tabs tabs__list inline-flex items-center", className)}
    >
      <span aria-hidden="true" className="tabs__indicator" />
      {children}
    </div>
  );
}
